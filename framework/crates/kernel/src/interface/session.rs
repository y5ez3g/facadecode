//! Interprets the CLI's `session` rules, looks up saved sessions and manages the run's session
//! file.
//!
//! A run can get its session ID at launch or from a hook, plugin or extension. The first line of
//! the run's session file holds that ID. If the CLI reports the path to its saved session, the
//! second line holds that path. Until the file at that path exists, the reader treats the session
//! as unsaved. An empty session file means the run has no recorded session.
//!
//! To keep readers from seeing a partial update, the writer syncs a temporary file in the same
//! folder and renames it over the session file. It never creates the run's folder, so a late hook
//! cannot recreate a folder that the daemon has removed.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use facade_base::files;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::system::home_folder_in;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::interface::history::{Folder, History, SavedSession, uuid};
use crate::interface::rule_text::{Wrong, given, is_literal};
use crate::interface::{Catalog, Cli, Env, Profile};

/// What the session file is called inside a run's folder.
pub const SESSION_FILE: &str = "session";

/// The private OSC 7577 reader state.
pub const RESUME_TOKEN: &str = "resume-token";

/// An empty file for the lifetime of a run. The session file itself is replaced on each write.
pub const SESSION_LOCK: &str = "session.lock";

/// START-16. The hook and the terminal writer must share this lock even if the token
/// file is temporarily unavailable. Neither writer creates files for a retired run.
fn lock_session(run: &Path) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .open(run.join(SESSION_LOCK))?;
    file.lock()?;
    Ok(file)
}

/// Only the terminal reader updates sender state.
pub fn lock_resume_token(run: &Path) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .open(run.join(RESUME_TOKEN))?;
    file.lock()?;
    Ok(file)
}

/// A session file never needs more: one ID, one path, two newlines.
const SESSION_FILE_LIMIT: u64 = 4096;

/// What `read_session_file` says of a file in the wrong shape.
const MISSHAPEN: &str = "it does not hold one canonical session ID, and maybe the absolute path of \
                         its file, a line each";

/// Stands for the session's ID in `resume` and `new`.
const SESSION_ID: &str = "${session_id}";

/// How the CLI's session is reported and resumed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionRule {
    /// The arguments that resume a session, with one `${session_id}`, before the CLI's other
    /// arguments.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Vec<String>")]
    pub resume: Option<Vec<String>>,
    /// The arguments for starting a session with a UUID chosen by Facade Framework. They must
    /// contain exactly one `${session_id}` placeholder and require `session.resume`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Vec<String>")]
    pub(super) new: Option<Vec<String>>,
    /// The options that choose a session at start, in every spelling (START-64).
    #[serde(default)]
    pub(super) options: Vec<String>,
    /// The options that take the first prompt as their value. Include the leading dashes in each
    /// option name. An entry of `--` means that everything after `--` is the prompt. The arguments
    /// saved for a resume omit the prompt (START-64). If this field is absent, all positional
    /// arguments form the prompt.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Vec<String>")]
    pub prompt: Option<Vec<String>>,
}

impl SessionRule {
    pub(super) fn check(&self) -> Result<(), Wrong> {
        if self.new.is_some() && self.resume.is_none() {
            return Err(Wrong::value(
                "session.new",
                "session.new needs session.resume",
            ));
        }
        let options = self.prompt.as_deref().unwrap_or_default();
        if let Some(index) = options.iter().position(|option| !option.starts_with('-')) {
            let problem = format!(
                "session.prompt contains {:?}. Include the leading dash or dashes",
                options[index]
            );
            return Err(Wrong::value(format!("session.prompt[{index}]"), problem));
        }
        for (field, words) in [("resume", &self.resume), ("new", &self.new)] {
            let Some(words) = words else {
                continue;
            };
            let at = |problem: String| Wrong::value(format!("session.{field}"), problem);
            if words.iter().any(|word| word.contains('\0')) {
                return Err(at(format!(
                    "session.{field} contains a NUL character. Remove all NUL characters"
                )));
            }
            let named: usize = words
                .iter()
                .map(|word| word.matches(SESSION_ID).count())
                .sum();
            let literal = words
                .iter()
                .all(|word| is_literal(&word.replace(SESSION_ID, "")));
            if named != 1 || !literal {
                return Err(at(format!(
                    "session.{field} must contain exactly one placeholder. Use {SESSION_ID}"
                )));
            }
        }
        Ok(())
    }
}

/// What a CLI's driver knows of its sessions.
pub trait Session {
    /// Returns the canonical form of `text` if it is a valid session ID for this CLI.
    fn canonical_id(&self, text: &str) -> Option<String> {
        uuid(text)
    }

    /// The sessions in the CLI's own history.
    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody>;

    /// The session in `file`, where the CLI said it keeps the session. The CLI's history is read
    /// where this has none, as for a CLI whose sessions are read only there. An error ends the
    /// search.
    fn read_reported(
        &self,
        _file: &Path,
        _folder: &Folder,
    ) -> Result<Option<SavedSession>, ErrorBody> {
        Ok(None)
    }
}

/// What a hook says of the run's session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SessionChange {
    /// Nothing.
    #[default]
    Ignore,
    /// None is selected.
    Clear,
    /// This one is selected.
    Set(Reported),
}

impl SessionChange {
    /// Updates the session file in the run folder `run`. The caller must verify the folder first.
    /// `Clear` clears the recorded session and `Set` records its session as given. The file stays
    /// unchanged if the change is `Ignore` or the write fails.
    pub fn save(&self, run: &Path) -> io::Result<()> {
        let session = match self {
            SessionChange::Ignore => return Ok(()),
            SessionChange::Clear => None,
            SessionChange::Set(session) => Some(session),
        };
        // Older runs have hooks but no terminal reporter or session lock.
        let _lock = match lock_session(run) {
            Ok(file) => Some(file),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        write_session_file(&run.join(SESSION_FILE), session)
    }
}

/// A session as its CLI reported it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reported {
    /// The CLI's ID for the session.
    pub id: String,
    /// Where the CLI keeps the session, an absolute path, if it says. Until this file exists the
    /// session is not saved.
    pub saved_in: Option<PathBuf>,
}

impl Reported {
    /// A session already saved, such as the one a resume picks up.
    pub fn saved(id: &str) -> Reported {
        Reported {
            id: id.to_string(),
            saved_in: None,
        }
    }
}

/// The refusal for a resume with no recorded session to continue (LIFE-24).
fn no_saved_session() -> ErrorBody {
    ErrorBody::new(
        Reason::Unavailable,
        "This agent has no saved session to resume.",
    )
}

impl Catalog {
    /// The canonical spelling of `text`, where it is a session ID of some CLI's, for a caller that
    /// does not know whose it is.
    pub fn canonical_session_id(&self, text: &str) -> Option<String> {
        (self.clis().iter()).find_map(|cli| cli.canonical_session_id(text))
    }
}

impl Cli {
    /// Returns the canonical form of `text` if it is a valid session ID for this CLI.
    pub fn canonical_session_id(&self, text: &str) -> Option<String> {
        self.driver().canonical_id(text)
    }

    /// The session that `command`, a command line of this CLI, resumes. None where it names none.
    pub fn resumed_session(&self, command: &[String]) -> Option<String> {
        let (grammar, options) = (self.profile().arguments(), &self.profile().session.options);
        let named = grammar
            .options(command)
            .find(|option| grammar.is_one_of(&option.name, options))?;
        self.canonical_session_id(&named.value?)
    }

    /// Decides which session a resume continues (LIFE-24). A CLI without `session.new`
    /// continues its recorded session. With `session.new`: a session the last run reported but
    /// whose file is not there begins a new one; where the report names the file the CLI keeps
    /// the session in and it exists, or where the history holds the session, or where the history
    /// cannot be read, the recorded session continues; where the history has lost it, a new
    /// session begins. `Ok(None)` begins a new session. With no recorded session at all, the
    /// resume is refused.
    pub fn session_to_resume<'a>(
        &self,
        id: Option<&'a str>,
        reported_unsaved: bool,
        named: Option<&Path>,
        saved: &dyn Fn() -> Result<Option<SavedSession>, ErrorBody>,
    ) -> Result<Option<&'a str>, ErrorBody> {
        if self.profile().session.new.is_none() {
            return match id {
                Some(id) => Ok(Some(id)),
                None => Err(no_saved_session()),
            };
        }
        if reported_unsaved {
            return Ok(None);
        }
        let Some(id) = id else {
            return Err(no_saved_session());
        };
        if named.is_some_and(|file| file.exists()) {
            return Ok(Some(id));
        }
        Ok(match saved() {
            Ok(Some(_)) | Err(_) => Some(id),
            Ok(None) => None,
        })
    }

    /// Whether a resume whose previous session the CLI never saved begins a new session: the CLI
    /// takes an ID for a new session (`session.new`) (LIFE-24).
    pub fn renews_unsaved_session(&self) -> bool {
        self.profile().session.new.is_some()
    }

    /// Lists the sessions the CLI would find in `folder` with this `environment` and these
    /// `arguments`. The folder must be an absolute local path. This call blocks.
    pub fn saved_sessions(
        &self,
        folder: &Path,
        environment: &Env,
        arguments: &[String],
    ) -> Result<Vec<SavedSession>, ErrorBody> {
        read_history(self, &Folder::new(folder, None), environment, arguments)
    }

    /// Looks up the full canonical `id`. The run's session file, `report`, can point directly to
    /// the transcript. Otherwise the lookup follows [`Self::saved_sessions`]. This call blocks.
    pub fn saved_session(
        &self,
        folder: &Path,
        environment: &Env,
        arguments: &[String],
        id: &str,
        report: Option<&Path>,
    ) -> Result<Option<SavedSession>, ErrorBody> {
        if self.canonical_session_id(id).as_deref() != Some(id) {
            return Ok(None);
        }
        let scope = Folder::new(folder, Some(id));
        if let Some(file) = report.and_then(|report| reported_path(self, report, id))
            && let Some(session) = self.driver().read_reported(&file, &scope)?
        {
            return Ok(Some(session));
        }
        Ok(read_history(self, &scope, environment, arguments)?
            .into_iter()
            .next())
    }
}

/// The arguments that resume `session`, its ID filled in as literal text. None for a CLI whose
/// sessions Facade Framework does not resume.
pub fn resume_args(profile: &Profile, session: &str) -> Option<Vec<String>> {
    let resume = profile.session.resume.as_ref()?;
    Some(with_id(resume, session))
}

/// `resume` with `session` in the place it names, as literal text.
pub(super) fn with_id(resume: &[String], session: &str) -> Vec<String> {
    resume
        .iter()
        .map(|arg| arg.replacen(SESSION_ID, session, 1))
        .collect()
}

/// The folder of `agent`'s run under `runs` (Facade Framework's `framework/runs/`), if exactly one
/// is there. Runs live in `<agent>/<run>/`; a resume clears the agent's older folders before making
/// its own.
pub fn run_folder(runs: &Path, agent: &str) -> Option<PathBuf> {
    let folders: Vec<PathBuf> = fs::read_dir(runs.join(agent))
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.is_dir())
        .collect();
    let [only] = <[PathBuf; 1]>::try_from(folders).ok()?;
    Some(only)
}

/// A session file as read.
#[derive(Debug, PartialEq, Eq)]
pub enum SessionFile {
    /// The session the CLI selected, saved.
    Session(String),
    /// The file is empty, so no session is selected, or the selected session is not saved yet.
    NoSession,
    /// There is no file.
    Missing,
    /// The file cannot be read, or holds something other than a session ID.
    Unreadable(String),
}

/// Reads the session file at `path`, refusing one over 4 KiB.
pub fn read_session_file(catalog: &Catalog, path: &Path) -> SessionFile {
    let text = match read_limited(path, SESSION_FILE_LIMIT) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return SessionFile::Missing,
        Err(err) => return SessionFile::Unreadable(err.to_string()),
    };
    if text.is_empty() {
        return SessionFile::NoSession;
    }
    match recorded(&text, |id| catalog.canonical_session_id(id)) {
        None => SessionFile::Unreadable(MISSHAPEN.into()),
        Some(Recorded {
            saved_in: Some(kept),
            ..
        }) if !kept.exists() => SessionFile::NoSession,
        Some(Recorded { id, .. }) => SessionFile::Session(id.to_string()),
    }
}

/// START-16. Keep a hook's transcript path even if the transcript does not exist yet.
/// A failed read cannot establish that the ID changed. Only new runs have terminal reports.
pub fn write_resumed_session(run: &Path, id: &str) -> io::Result<()> {
    let _lock = lock_session(run)?;
    let path = run.join(SESSION_FILE);
    match read_limited(&path, SESSION_FILE_LIMIT) {
        Ok(recorded) if recorded.lines().next() == Some(id) => return Ok(()),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    write_session_file(&path, Some(&Reported::saved(id)))
}

/// Writes `session` to the file at `path`, or writes an empty file if `session` is `None`. The
/// folder must already exist. Readers see either the complete old file or the complete new one. The
/// function syncs the file but does not sync the folder, so the old file may still be in place
/// after a system crash. If the write fails, any existing file remains unchanged.
pub fn write_session_file(path: &Path, session: Option<&Reported>) -> io::Result<()> {
    let text = session.map(file_text).unwrap_or_default();
    files::replace_private_file(path, |file| {
        file.write_all(text.as_bytes())?;
        files::sync_to_disk(file)
    })
}

fn read_history(
    cli: &Cli,
    scope: &Folder,
    environment: &Env,
    args: &[String],
) -> Result<Vec<SavedSession>, ErrorBody> {
    let home = home_folder_in(environment).map(|home| scope.selected.join(home));
    cli.driver().history(&History {
        profile: cli.profile(),
        scope,
        environment,
        args,
        home: home.as_deref(),
    })
}

/// The absolute native file reported for this session of `cli`, if the report can supply one.
pub fn reported_path(cli: &Cli, report: &Path, id: &str) -> Option<PathBuf> {
    let text = read_limited(report, SESSION_FILE_LIMIT).ok()?;
    let record = recorded(&text, |id| cli.canonical_session_id(id))?;
    if record.id != id {
        return None;
    }
    record.saved_in.map(Path::to_path_buf)
}

/// The lines of a session file that is not empty.
struct Recorded<'a> {
    id: &'a str,
    saved_in: Option<&'a Path>,
}

/// A session file's text taken apart: an ID as `canonical` spells it, then maybe an
/// absolute path, each ending in a newline. None for any other text.
fn recorded(text: &str, canonical: impl Fn(&str) -> Option<String>) -> Option<Recorded<'_>> {
    let lines = text.strip_suffix('\n')?;
    let (id, saved_in) = match lines.split_once('\n') {
        Some((id, path)) => (id, Some(path)),
        None => (lines, None),
    };
    if canonical(id).as_deref() != Some(id) {
        return None;
    }
    match saved_in {
        Some(path) if !is_one_absolute_path(path) => None,
        saved_in => Some(Recorded {
            id,
            saved_in: saved_in.map(Path::new),
        }),
    }
}

/// Whether `path` is absolute and has no line break.
pub(super) fn is_one_absolute_path(path: &str) -> bool {
    Path::new(path).is_absolute() && !path.contains(['\n', '\r'])
}

/// `path`'s text, or an error if it is longer than `limit` bytes.
fn read_limited(path: &Path, limit: u64) -> io::Result<String> {
    let mut text = String::new();
    File::open(path)?
        .take(limit + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > limit {
        return Err(io::Error::other(format!("it is larger than {limit} bytes")));
    }
    Ok(text)
}

/// The session file's text for this session.
fn file_text(session: &Reported) -> String {
    match &session.saved_in {
        Some(saved_in) => format!("{}\n{}\n", session.id, saved_in.display()),
        None => format!("{}\n", session.id),
    }
}

#[cfg(test)]
mod tests {
    use facade_base::test_support::TestFolder;
    use serde_json::json;

    use super::*;
    use crate::test_support::{catalog, rule_only};

    const ID: &str = "86da4482-2bae-4a45-b193-a5664c19826a";

    static ONE: Catalog = Catalog::new(&[rule_only(
        "one",
        r#"{"format":1,"catalog":{"cli":"one","display_name":"One","order":1},"program":{"name":"one"},
            "launch":{"arguments":{"reserved":[]}},"session":{},
            "typing":{},"reading":{}}"#,
    )]);

    fn folder(test: &str) -> TestFolder {
        TestFolder::new(&format!("session-{test}"))
    }

    fn saved(id: &str) -> Option<Reported> {
        Some(Reported::saved(id))
    }

    #[test]
    fn a_cli_whose_driver_names_no_id_form_takes_only_uuids() {
        let cli = ONE.get("one").unwrap().unwrap();
        for text in [ID, &ID.to_uppercase()] {
            assert_eq!(cli.canonical_session_id(text).as_deref(), Some(ID));
            assert_eq!(ONE.canonical_session_id(text).as_deref(), Some(ID));
        }
        for other in [
            &format!("sess_{ID}"),
            "ses_123",
            "ses_1F2e3D",
            "pickled-fighter",
            "86da4482",
            "",
        ] {
            assert_eq!(cli.canonical_session_id(other), None, "{other:?}");
        }
    }

    /// LIFE-24. A CLI with `session.new` begins a new session where the last run reported one
    /// whose file is not there, or where the history has lost the recorded session. It continues
    /// the recorded session where the report names a file that exists, where the history holds
    /// it, and where the history cannot be read. With no recorded session, the resume is refused.
    /// A CLI without `session.new` continues its recorded session.
    #[test]
    fn a_resume_continues_the_last_session_or_starts_a_new_one() {
        let resume = json!(["-r", "${session_id}"]);
        let catalog = catalog(&[
            ("one", json!({ "session": { "resume": resume } })),
            (
                "two",
                json!({
                    "catalog": { "order": 2 },
                    "session": { "new": ["-s", "${session_id}"], "resume": resume },
                }),
            ),
        ]);
        let [one, two] = ["one", "two"].map(|cli| catalog.get(cli).unwrap().unwrap());
        let dir = folder("resume-rule");
        let named = dir.join("session-file");
        std::fs::write(&named, "here").unwrap();
        let missing = dir.join("not-there");
        let (named, missing) = (named.as_path(), missing.as_path());
        let decide = |cli: &Cli,
                      id: Option<&'static str>,
                      reported_unsaved: bool,
                      file: Option<&Path>,
                      history: Option<bool>| {
            let saved = || match history {
                Some(true) => Ok(Some(SavedSession {
                    id: ID.to_string(),
                    folder: PathBuf::new(),
                    title: None,
                    modified_at: None,
                })),
                Some(false) => Ok(None),
                None => Err(ErrorBody::refused("The history cannot be read")),
            };
            cli.session_to_resume(id, reported_unsaved, file, &saved)
                .map_err(|error| error.message)
        };
        let refused = Err("This agent has no saved session to resume.".to_string());
        for (id, reported_unsaved, file, history, of_two) in [
            (None, false, None, Some(false), refused.clone()),
            (None, true, None, Some(false), Ok(None)),
            (Some(ID), true, None, Some(true), Ok(None)),
            (Some(ID), false, Some(named), Some(false), Ok(Some(ID))),
            (Some(ID), false, Some(missing), Some(false), Ok(None)),
            (Some(ID), false, None, Some(true), Ok(Some(ID))),
            (Some(ID), false, None, Some(false), Ok(None)),
            (Some(ID), false, None, None, Ok(Some(ID))),
            (Some(ID), false, Some(named), None, Ok(Some(ID))),
        ] {
            let of_one = match id {
                Some(id) => Ok(Some(id)),
                None => refused.clone(),
            };
            let case = format!("{id:?} {reported_unsaved} {history:?}");
            assert_eq!(
                decide(one, id, reported_unsaved, file, history),
                of_one,
                "one {case}"
            );
            assert_eq!(
                decide(two, id, reported_unsaved, file, history),
                of_two,
                "two {case}"
            );
        }
        assert!(!one.renews_unsaved_session() && two.renews_unsaved_session());
    }

    #[test]
    fn a_session_file_reads_as_its_session_none_missing_or_unreadable() {
        let dir = folder("read");
        let path = dir.join(SESSION_FILE);
        assert_eq!(read_session_file(&ONE, &path), SessionFile::Missing);
        write_session_file(&path, saved(ID).as_ref()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), format!("{ID}\n"));
        assert_eq!(
            read_session_file(&ONE, &path),
            SessionFile::Session(ID.into())
        );
        write_session_file(&path, None).unwrap();
        assert_eq!(read_session_file(&ONE, &path), SessionFile::NoSession);
        for wrong in [
            ID.to_string(),
            format!("{}\n", ID.to_uppercase()),
            format!("{ID}\n{ID}\n"),
            format!("{ID}\n/a\n/b\n"),
            "x".repeat(5000),
        ] {
            fs::write(&path, wrong).unwrap();
            assert!(matches!(
                read_session_file(&ONE, &path),
                SessionFile::Unreadable(_)
            ));
        }
        write_session_file(&path, saved(ID).as_ref()).unwrap();
        assert!(facade_base::test_support::is_private(&path).unwrap());
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "no temporary file is left"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A session the CLI names the file of counts once that file exists: until it saved the
    /// session, nothing can resume it.
    #[test]
    fn a_session_counts_once_the_file_its_cli_saves_it_in_exists() {
        let dir = folder("saved");
        let path = dir.join(SESSION_FILE);
        let transcript = dir.join("transcript.jsonl");
        let reported = Reported {
            id: ID.into(),
            saved_in: Some(transcript.clone()),
        };
        write_session_file(&path, Some(&reported)).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{ID}\n{}\n", transcript.display())
        );
        assert_eq!(
            read_session_file(&ONE, &path),
            SessionFile::NoSession,
            "not saved yet"
        );
        fs::write(&transcript, "{}\n").unwrap();
        assert_eq!(
            read_session_file(&ONE, &path),
            SessionFile::Session(ID.into())
        );
        fs::write(&path, format!("{ID}\nrelative.jsonl\n")).unwrap();
        assert!(
            matches!(read_session_file(&ONE, &path), SessionFile::Unreadable(_)),
            "a path that is not absolute names no file"
        );
    }

    #[test]
    fn a_session_file_whose_folder_was_removed_is_not_written() {
        let dir = folder("removed");
        fs::remove_dir(&dir).unwrap();
        assert!(write_session_file(&dir.join(SESSION_FILE), saved(ID).as_ref()).is_err());
        assert!(!dir.exists(), "the folder is never created again");
    }
}
