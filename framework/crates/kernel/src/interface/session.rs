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
use std::time::SystemTime;

use facade_base::files;
use facade_base::model::error::ErrorBody;
use facade_base::system::home_folder_in;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::interface::catalog::{Catalog, Cli, Env, Profile, given, is_literal};
use crate::interface::history::{Folder, History, SavedSession, uuid};
use crate::interface::rule_text::Wrong;

/// What the session file is called inside a run's folder.
pub const SESSION_FILE: &str = "session";

/// A session file never needs more: one ID, one path, two newlines.
const SESSION_FILE_LIMIT: u64 = 4096;

/// What `read_session_file` says of a file in the wrong shape.
const MISSHAPEN: &str = "it does not hold one canonical session ID, and maybe the absolute path of \
                         its file, a line each";

/// Stands for the session's ID in `resume` and `new`.
const SESSION_ID: &str = "${session_id}";

/// Maximum length of the alphanumeric part of a session ID.
const ID_LIMIT: usize = 64;

/// Maximum length of two words joined by a hyphen.
const PAIR_LIMIT: usize = 64;

/// How the CLI's session is reported and resumed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionRule {
    /// How a running CLI's session is known.
    pub capture: Capture,
    /// The session ID formats the CLI accepts. If the rule specifies `session.new`, this list must
    /// include `uuid` because Facade Framework generates UUIDs.
    #[serde(default = "uuids")]
    pub(crate) id: Vec<IdForm>,
    /// The arguments that resume a session, with one `${session_id}`, before the CLI's other
    /// arguments.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Vec<String>")]
    pub resume: Option<Vec<String>>,
    /// The arguments that start a session with the ID Facade Framework picks, with one
    /// `${session_id}`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Vec<String>")]
    pub(crate) new: Option<Vec<String>>,
    /// Whether the daemon must find a session in the CLI's history before it can reopen that
    /// session.
    #[serde(default)]
    pub(crate) resume_requires_saved_session: bool,
    /// The options that choose a session at start, in every spelling (START-64).
    #[serde(default)]
    pub(crate) options: Vec<String>,
    /// The subcommands that choose a session at start (START-64).
    #[serde(default)]
    pub(crate) subcommands: Vec<String>,
    /// Options a start may hold only with a session ID as their value (LIFE-48).
    #[serde(default)]
    pub(crate) needs_id: Vec<String>,
    /// How the CLI takes a start prompt, which the words saved for a resume leave out
    /// (START-64).
    #[serde(default)]
    pub prompt: Prompt,
    /// How the CLI's hooks report and answer.
    #[serde(default)]
    pub(crate) report: ReportRule,
    /// What differs on Windows.
    #[serde(default)]
    pub(crate) windows: SessionWindows,
}

impl SessionRule {
    /// The canonical spelling of `text`, where it is a session ID of the CLI's.
    pub fn canonical_id(&self, text: &str) -> Option<String> {
        self.id.iter().find_map(|form| form.canonical(text))
    }

    pub(crate) fn check(&self) -> Result<(), Wrong> {
        let prefixes = self.id.iter().filter_map(|form| match form {
            IdForm::PrefixedUuid(prefix) | IdForm::PrefixedWord(prefix) => Some(prefix),
            IdForm::Uuid | IdForm::WordPair => None,
        });
        if self.id.is_empty() || prefixes.into_iter().any(String::is_empty) {
            return Err(Wrong::value(
                "session.id",
                "session.id must contain at least one ID format. For prefixed_uuid and \
                 prefixed_word, use a nonempty prefix",
            ));
        }
        if self.new.is_some() && !self.id.contains(&IdForm::Uuid) {
            return Err(Wrong::value(
                "session.id",
                "session.new needs uuid in session.id, as the ID Facade Framework picks is a UUID",
            ));
        }
        let options = &self.prompt.options;
        if let Some(index) = options.iter().position(|option| !option.starts_with('-')) {
            let problem = format!(
                "session.prompt.options contains {:?}. Include the leading dash or dashes",
                options[index]
            );
            return Err(Wrong::value(
                format!("session.prompt.options[{index}]"),
                problem,
            ));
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
        match (self.capture, &self.resume, &self.new) {
            (Capture::None, Some(_), _) => Err(Wrong::value(
                "session.resume",
                "session.resume needs a captured session",
            )),
            (Capture::None, _, Some(_)) => Err(Wrong::value(
                "session.new",
                "session.new needs a captured session",
            )),
            (Capture::Launch, _, None) => Err(Wrong::value(
                "session.capture",
                "a CLI whose session is captured at launch needs session.new",
            )),
            (Capture::Launch | Capture::SessionStart, None, _) => Err(Wrong::value(
                "session.capture",
                "a CLI whose session is captured needs session.resume",
            )),
            _ => Ok(()),
        }
    }
}

/// How a running CLI's session is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Capture {
    /// It is not.
    None,
    /// Facade Framework generates an ID for a new session and passes it to the CLI using
    /// `session.new`. Each option listed in `session.needs_id` requires an explicit session ID.
    Launch,
    /// The CLI reports the session it opens. If the rule specifies `session.new` and the launch
    /// arguments do not select a session, Facade Framework supplies the initial ID. The CLI still
    /// reports later changes.
    SessionStart,
}

/// A form of session ID. Each has one canonical spelling.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IdForm {
    /// A UUID, kept in lowercase.
    Uuid,
    /// The exact prefix followed by a UUID. Only the UUID is converted to lowercase.
    PrefixedUuid(String),
    /// The exact prefix followed by 1 to 64 ASCII letters or digits. Case is preserved.
    PrefixedWord(String),
    /// Two words of ASCII lowercase letters joined by a hyphen, 64 characters at most.
    WordPair,
}

impl IdForm {
    fn canonical(&self, text: &str) -> Option<String> {
        match self {
            IdForm::Uuid => uuid(text),
            IdForm::PrefixedUuid(prefix) => {
                Some(format!("{prefix}{}", uuid(text.strip_prefix(prefix)?)?))
            }
            IdForm::PrefixedWord(prefix) => {
                is_alphanumeric_id(text.strip_prefix(prefix)?).then(|| text.to_string())
            }
            IdForm::WordPair => is_word_pair(text).then(|| text.to_string()),
        }
    }
}

/// How the CLI takes a start prompt.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Prompt {
    /// Which positional arguments form the start prompt.
    #[serde(default)]
    pub words: PromptWords,
    /// The options whose value is the prompt, written with their dashes.
    #[serde(default)]
    pub options: Vec<String>,
}

/// Which positional arguments form the start prompt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PromptWords {
    /// None of them.
    #[default]
    None,
    /// All of them.
    All,
    /// Those after the end of the options.
    AfterEnd,
}

/// How the CLI's hooks report and answer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReportRule {
    /// Whether a hook shared in a project finds the run by the CLI process that started it
    /// (LIFE-48).
    #[serde(default)]
    pub(crate) parent_is_program: bool,
    /// Whether the hook's launch argument counts as merged settings in the launch notes.
    #[serde(default)]
    pub(crate) hook_settings: bool,
}

/// What differs on Windows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionWindows {
    /// How the CLI runs a hook's command.
    #[serde(default)]
    pub(crate) hook: HookShell,
    /// The events whose command runs in another way.
    #[serde(default)]
    pub(crate) events: HookEvents,
}

impl SessionWindows {
    /// How the CLI runs the command of `event` on Windows.
    pub(crate) fn shell(&self, event: &str) -> HookShell {
        match (event, self.events.title) {
            ("title", Some(shell)) => shell,
            _ => self.hook,
        }
    }
}

/// How a CLI runs a hook's command on Windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HookShell {
    /// As encoded PowerShell.
    #[default]
    Encoded,
    /// As words of a POSIX shell.
    Shell,
    /// As it is.
    Verbatim,
}

/// The events whose command runs in another way than `session.windows.hook`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookEvents {
    /// The title event. As `session.windows.hook` without it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "HookShell")]
    pub(crate) title: Option<HookShell>,
}

/// What a CLI's driver knows of its sessions.
pub trait Session {
    /// The sessions in the CLI's own history.
    fn history(&self, _history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        Ok(Vec::new())
    }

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

    /// Whether the process `pid`, started at `started`, has `session` open.
    fn has_session_open(
        &self,
        _folder: &Path,
        _env: &Env,
        _session: &str,
        _pid: u32,
        _started: SystemTime,
    ) -> Result<bool, ErrorBody> {
        Ok(false)
    }

    /// Whether `session`, which a hook reported, is the run's own as far as `env` tells, and not
    /// one the run started.
    fn owns_session(&self, _profile: &Profile, _env: &Env, _session: &str) -> bool {
        true
    }

    /// What a hook of the CLI's does: what it says of the run's session, and what it prints. A hook
    /// the driver has no use for changes nothing and prints nothing.
    fn on_hook(&self, _event: &HookEvent) -> HookOutcome {
        HookOutcome::default()
    }
}

/// A hook of the CLI's that ran `facade hook`.
pub enum HookEvent<'a> {
    /// The run started: `facade hook instructions <cli>`.
    Instructions(&'a RunStart<'a>),
    /// The CLI asks whether a tool may run: `facade hook approve <cli>`. `server` is the run's MCP
    /// server, as the variable with the role `approval_server` names it.
    Approve {
        /// The JSON payload from the approval hook.
        input: &'a Value,
        /// The run's MCP server name, if supplied.
        server: Option<&'a str>,
    },
    /// The person submitted a prompt: `facade hook session-prompt <file> <cli>`. The driver answers
    /// with the session its input names, as the CLI wrote it.
    Prompt {
        /// The JSON payload from the prompt hook.
        input: &'a Value,
    },
    /// The CLI wants its title: `facade hook title`.
    Title {
        /// The raw input to the title hook.
        input: &'a [u8],
    },
}

/// What the hook at a run's start has to work with.
#[derive(Default)]
pub struct RunStart<'a> {
    /// The hook's input, read as JSON. None where there was none or it was not JSON.
    pub input: Option<&'a Value>,
    /// The run's own session, as the CLI's environment names it to its hooks.
    pub own_session: Option<&'a str>,
    /// The instructions of the agent the run is, as the run's start wrote them.
    pub instructions: Option<&'a str>,
}

/// What a hook does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HookOutcome {
    /// How the hook changes the current session.
    pub session: SessionChange,
    /// What the hook prints.
    pub output: Option<String>,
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

impl Catalog {
    /// The canonical spelling of `text`, where it is a session ID of some CLI's, for a caller that
    /// does not know whose it is.
    pub fn canonical_session_id(&self, text: &str) -> Option<String> {
        (self.clis().iter()).find_map(|cli| cli.canonical_session_id(text))
    }
}

impl Cli {
    /// The canonical spelling of `text`, where it is a session ID of this CLI's (`session.id`).
    pub fn canonical_session_id(&self, text: &str) -> Option<String> {
        self.profile().session.canonical_id(text)
    }

    /// Whether Facade Framework can resume the CLI's sessions.
    pub fn resumes(&self) -> bool {
        self.profile().session.resume.is_some()
    }

    /// Whether a stopped run of the CLI resumes only if its history holds the session.
    pub fn requires_saved_session(&self) -> bool {
        self.profile().session.resume_requires_saved_session
    }

    /// Whether a resume of a run whose session the CLI never saved starts a new session: the CLI
    /// reports its session and takes the ID Facade Framework picks for a new one (LIFE-24).
    pub fn renews_unsaved_session(&self) -> bool {
        let session = &self.profile().session;
        session.capture == Capture::SessionStart && session.new.is_some()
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

    /// Whether the process `pid`, started at `started`, has the session `id` open
    /// ([`Session::has_session_open`]). An ID that is not canonical names none. Blocking.
    pub fn has_session_open(
        &self,
        folder: &Path,
        env: &Env,
        id: &str,
        pid: u32,
        started: SystemTime,
    ) -> Result<bool, ErrorBody> {
        if self.canonical_session_id(id).as_deref() != Some(id) {
            return Ok(false);
        }
        (self.driver()).has_session_open(folder, env, id, pid, started)
    }
}

/// Whether `command`, the command line of a run, gave the CLI `session` as a new session's ID.
pub fn starts_session(cli: &Cli, command: &str, session: &str) -> bool {
    (cli.profile().session.new.as_deref()).is_some_and(|new| {
        with_id(new, session)
            .iter()
            .all(|word| command.contains(word))
    })
}

/// Whether the CLI can tell its session to a run that started without one.
pub fn captures_on_start(cli: &Cli) -> bool {
    cli.profile().session.capture != Capture::None
}

/// The arguments that resume `session`, its ID filled in as literal text. None for a CLI whose
/// sessions Facade Framework does not resume.
pub fn resume_args(profile: &Profile, session: &str) -> Option<Vec<String>> {
    let resume = profile.session.resume.as_ref()?;
    Some(with_id(resume, session))
}

/// `resume` with `session` in the place it names, as literal text.
pub(crate) fn with_id(resume: &[String], session: &str) -> Vec<String> {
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

/// Makes the session file at `path` record `session`, or no session. Its folder must already
/// exist. On an error the file holds what it held before.
pub fn write_session_file(path: &Path, session: Option<&Reported>) -> io::Result<()> {
    let text = session.map(file_text).unwrap_or_default();
    replace_with(path, &text, &|from, to| fs::rename(from, to))
}

fn uuids() -> Vec<IdForm> {
    vec![IdForm::Uuid]
}

fn is_alphanumeric_id(tail: &str) -> bool {
    (1..=ID_LIMIT).contains(&tail.len()) && tail.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_word_pair(text: &str) -> bool {
    let word = |word: &str| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase());
    text.len() <= PAIR_LIMIT
        && text
            .split_once('-')
            .is_some_and(|(first, second)| word(first) && word(second))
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
pub(crate) fn is_one_absolute_path(path: &str) -> bool {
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

/// Puts `text` at `path` through a synced temporary file, moved over it by `rename`. The folder is
/// not synced: after a crash of the system the path holds the old file or the new one, whole.
fn replace_with(
    path: &Path,
    text: &str,
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let folder = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no folder"))?;
    let (temporary, file) = temporary_in(folder)?;
    let moved = fill(file, text).and_then(|()| rename(&temporary, path));
    if moved.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    moved
}

/// A fresh owner-only file in `folder`, named after this process and a counter so that no two
/// writers share it.
fn temporary_in(folder: &Path) -> io::Result<(PathBuf, File)> {
    let pid = std::process::id();
    let mut options = files::private_options();
    options.write(true).create_new(true);
    let mut attempt = 0u32;
    loop {
        let temporary = folder.join(format!(".{SESSION_FILE}.{pid}.{attempt}"));
        match options.open(&temporary) {
            Ok(file) => return Ok((temporary, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists && attempt < 100 => attempt += 1,
            Err(err) => return Err(err),
        }
    }
}

/// Writes `text` into `file` and syncs it.
fn fill(mut file: File, text: &str) -> io::Result<()> {
    file.write_all(text.as_bytes())?;
    files::sync_to_disk(&file)
}

#[cfg(test)]
mod tests {
    use facade_base::test_support::TestFolder;
    use serde_json::json;

    use super::*;
    use crate::interface::catalog::Registration;
    use crate::test_support::catalog;

    const ID: &str = "86da4482-2bae-4a45-b193-a5664c19826a";

    static ONE: Catalog = Catalog::new(&[Registration::rule_only(
        "one",
        r#"{"format":1,"catalog":{"cli":"one","display_name":"One","order":1},"program":{"name":"one"},
            "launch":{"arguments":{"reserved":[]}},"project":{},"mcp":{},"session":{"capture":"none"},
            "typing":{},"reading":{}}"#,
    )]);

    fn folder(test: &str) -> TestFolder {
        TestFolder::new(&format!("session-{test}"))
    }

    fn saved(id: &str) -> Option<Reported> {
        Some(Reported::saved(id))
    }

    #[test]
    fn a_cli_whose_json_names_no_id_form_takes_only_uuids() {
        let rule: SessionRule =
            serde_json::from_value(json!({ "capture": "session_start" })).unwrap();
        assert_eq!(rule.canonical_id(ID).as_deref(), Some(ID));
        assert_eq!(rule.canonical_id(&ID.to_uppercase()).as_deref(), Some(ID));
        for other in [
            &format!("sess_{ID}"),
            "ses_123",
            "ses_1F2e3D",
            "pickled-fighter",
            "86da4482",
            "",
        ] {
            assert_eq!(rule.canonical_id(other), None, "{other:?}");
        }
    }

    #[test]
    fn a_session_id_has_the_forms_its_cli_gives_and_one_spelling() {
        let forms = json!([
            "uuid", { "prefixed_uuid": "run_" }, { "prefixed_word": "w_" }, "word_pair"
        ]);
        let catalog = catalog(&[
            ("one", json!({})),
            (
                "two",
                json!({ "catalog": { "order": 2 }, "session": { "id": forms } }),
            ),
        ]);
        let [one, two] = ["one", "two"].map(|cli| catalog.get(cli).unwrap().unwrap());
        let upper = ID.to_ascii_uppercase();
        assert_eq!(one.canonical_session_id(&upper).as_deref(), Some(ID));
        let longest = format!("w_{}", "a".repeat(64));
        for (text, canonical) in [
            (format!("run_{upper}"), Some(format!("run_{ID}"))),
            ("w_7aB".into(), Some("w_7aB".into())),
            (longest.clone(), Some(longest.clone())),
            (format!("{longest}a"), None),
            ("quiet-harbor".into(), Some("quiet-harbor".into())),
            ("Quiet-harbor".into(), None),
            ("w_".into(), None),
            ("W_7aB".into(), None),
            ("run_7aB".into(), None),
            (String::new(), None),
        ] {
            assert_eq!(one.canonical_session_id(&text), None, "{text}");
            assert_eq!(two.canonical_session_id(&text), canonical, "{text}");
            assert_eq!(catalog.canonical_session_id(&text), canonical, "{text}");
        }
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
    fn a_failed_rename_keeps_the_old_file() {
        let dir = folder("failures");
        let path = dir.join(SESSION_FILE);
        write_session_file(&path, saved(ID).as_ref()).unwrap();
        let other = "96da4482-2bae-4a45-b193-a5664c19826a";
        let refused = replace_with(&path, &file_text(&Reported::saved(other)), &|_, _| {
            Err(io::Error::other("rename refused"))
        });
        assert!(refused.is_err());
        assert_eq!(
            read_session_file(&ONE, &path),
            SessionFile::Session(ID.into()),
            "the old session stays"
        );
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "the temporary file is removed"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_session_file_whose_folder_was_removed_is_not_written() {
        let dir = folder("removed");
        fs::remove_dir(&dir).unwrap();
        assert!(write_session_file(&dir.join(SESSION_FILE), saved(ID).as_ref()).is_err());
        assert!(!dir.exists(), "the folder is never created again");
    }
}
