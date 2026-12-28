//! Grok Build keeps its sessions in its home folder, `GROK_HOME` or `~/.grok`, in one of two
//! layouts. The unified build keeps each in `agent-host/sessions/<id>/`, its folder in
//! `meta.json`; the stable build keeps each in `sessions/<folder>/<id>/`, the folder
//! percent-encoded in the name. Both keep the prompts sent in a folder in
//! `sessions/<folder>/prompt_history.jsonl`. A session is saved once a prompt was sent in it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use facade_base::files::{ReadError, directory_entries, metadata, read_small};
use facade_base::model::error::ErrorBody;
use facade_base::system::env_var;
use facade_kernel::interface::history::{Folder, History, SavedSession, store_error, title, uuid};
use facade_kernel::interface::session::{LastSession, Resume, Session};
use serde::Deserialize;

use super::Driver;

impl Session for Driver {
    /// Continues the recorded session if Grok Build saved it or the last run reported a session
    /// that Grok Build had yet to save.
    fn session_to_resume<'a>(&self, last: &LastSession<'a, '_>) -> Result<Resume<'a>, ErrorBody> {
        let Some(id) = last.id else {
            return Ok(Resume::NoSession);
        };
        let resumes = last.reported_unsaved || (last.saved)()?;
        Ok(if resumes {
            Resume::Continue(id)
        } else {
            Resume::NoSession
        })
    }

    fn history(&self, history: &History) -> Result<Vec<SavedSession>, ErrorBody> {
        let scope = history.scope;
        let Some(root) = home_root(scope.selected, history.home, history.environment) else {
            return Ok(Vec::new());
        };
        list(&root, scope).map_err(store_error)
    }
}

/// Grok Build's home folder in `environment`, for a launch in `folder`.
fn home_root(
    folder: &Path,
    home: Option<&Path>,
    environment: &BTreeMap<String, String>,
) -> Option<PathBuf> {
    env_var(environment, "GROK_HOME")
        .filter(|value| !value.trim().is_empty())
        .map(|path| folder.join(path))
        .or_else(|| home.map(|home| home.join(".grok")))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    #[serde(default)]
    workspace_paths: Vec<PathBuf>,
    title: Option<String>,
    created_at_ms: Option<i64>,
    updated_at_ms: Option<i64>,
    #[serde(default)]
    is_archived: bool,
}

#[derive(Deserialize)]
struct Prompt {
    session_id: String,
    prompt: String,
}

fn list(root: &Path, scope: &Folder<'_>) -> Result<Vec<SavedSession>, ReadError> {
    let folders = folder_stores(root, scope)?;
    let mut prompts = BTreeMap::new();
    for store in &folders {
        first_prompts(&store.join("prompt_history.jsonl"), &mut prompts)?;
    }
    let mut result = unified(root, scope, &prompts)?;
    for store in &folders {
        for session in directory_entries(store, |name| {
            uuid(name).is_some_and(|id| scope.includes_id(&id))
        })? {
            let Some(id) = session.file_name().and_then(|name| uuid(name.to_str()?)) else {
                continue;
            };
            if result.iter().any(|saved| saved.id == id) {
                continue;
            }
            let Some(history) = metadata(&session.join("chat_history.jsonl"))?
                .filter(|history| history.is_file() && history.len() > 0)
            else {
                continue;
            };
            let prompt = prompts.get(&id).map(String::as_str);
            result.push(scope.session(id, title(None, prompt), history.modified().ok()));
        }
    }
    Ok(result)
}

/// The unified build's sessions in `scope`.
fn unified(
    root: &Path,
    scope: &Folder<'_>,
    prompts: &BTreeMap<String, String>,
) -> Result<Vec<SavedSession>, ReadError> {
    let mut result = Vec::new();
    let sessions = root.join("agent-host").join("sessions");
    for session in directory_entries(&sessions, |name| {
        uuid(name).is_some_and(|id| scope.includes_id(&id))
    })? {
        let Some(id) = session.file_name().and_then(|name| uuid(name.to_str()?)) else {
            continue;
        };
        let Some(meta) = read_meta(&session.join("meta.json"))? else {
            continue;
        };
        let prompt = prompts.get(&id).map(String::as_str);
        // A session no prompt was sent in has neither a title nor an update.
        let sent = meta.updated_at_ms.is_some() || meta.title.is_some() || prompt.is_some();
        if meta.is_archived || !sent || !meta.workspace_paths.iter().any(|path| scope.matches(path))
        {
            continue;
        }
        let Some(store) =
            metadata(&session.join("session.sqlite"))?.filter(|store| store.is_file())
        else {
            continue;
        };
        let at = (meta.updated_at_ms.and_then(time))
            .or_else(|| store.modified().ok())
            .or_else(|| meta.created_at_ms.and_then(time));
        result.push(scope.session(id, title(meta.title.as_deref(), prompt), at));
    }
    Ok(result)
}

/// Returns the time `ms` milliseconds after the Unix epoch, or `None` if `ms` is negative.
fn time(ms: i64) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_millis(u64::try_from(ms).ok()?))
}

/// Reads the session metadata. Returns `None` if the file is missing or incomplete, as it may be
/// while Grok Build is writing it.
fn read_meta(file: &Path) -> Result<Option<Meta>, ReadError> {
    let bytes = read_small(file, 1024 * 1024)?;
    Ok(bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
}

/// The folders of `sessions/` that hold what Grok Build keeps for a folder of `scope`.
fn folder_stores(root: &Path, scope: &Folder<'_>) -> Result<Vec<PathBuf>, ReadError> {
    directory_entries(&root.join("sessions"), |name| {
        decoded(name).is_some_and(|folder| scope.matches(Path::new(&folder)))
    })
}

/// A percent-encoded folder name's text.
fn decoded(name: &str) -> Option<String> {
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Adds each session's first prompt in `file` to `prompts`.
fn first_prompts(file: &Path, prompts: &mut BTreeMap<String, String>) -> Result<(), ReadError> {
    let Some(bytes) = read_small(file, 16 * 1024 * 1024)? else {
        return Ok(());
    };
    for line in bytes.split(|byte| *byte == b'\n') {
        let Ok(prompt) = serde_json::from_slice::<Prompt>(line) else {
            continue;
        };
        if let Some(id) = uuid(&prompt.session_id) {
            prompts.entry(id).or_insert(prompt.prompt);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use facade_base::test_support::TestFolder;
    use serde_json::json;

    use super::*;
    use crate::test_support::{
        HOST, ID, PERSON, SessionReport, built_in as rule, replays, report, resume, resumed_after,
        start, words,
    };

    /// Grok Build needs a recorded session ID to resume. It continues if the session was saved or
    /// the last run reported an unsaved session (START-51).
    #[test]
    fn a_resume_needs_a_session_that_was_saved_or_reported() {
        let (continued, refused) = (Some(Resume::Continue(ID)), Some(Resume::NoSession));
        assert_eq!(resumed_after("grok", None, false), [refused; 3]);
        assert_eq!(resumed_after("grok", None, true), [refused; 3]);
        assert_eq!(resumed_after("grok", Some(ID), true), [continued; 3]);
        assert_eq!(
            resumed_after("grok", Some(ID), false),
            [continued, refused, None]
        );
    }

    const UNIFIED: &str = "d800a3ad-be2d-444d-aa27-ab4a86429fdc";
    const STABLE: &str = "32381e23-b039-43f1-b825-ebbecefeddc6";
    const EMPTY: &str = "5ce425dd-e276-475e-8cbe-e306c9e575e4";
    const ELSEWHERE: &str = "8cc13997-e73b-43cb-b91c-fac9b7f33a08";

    fn encoded(folder: &Path) -> String {
        folder
            .to_string_lossy()
            .bytes()
            .map(|byte| match byte {
                b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    (byte as char).to_string()
                }
                _ => format!("%{byte:02X}"),
            })
            .collect()
    }

    fn unified_session(root: &Path, id: &str, meta: serde_json::Value) {
        let session = root.join("agent-host/sessions").join(id);
        fs::create_dir_all(&session).unwrap();
        fs::write(session.join("meta.json"), meta.to_string()).unwrap();
        fs::write(session.join("session.sqlite"), "db").unwrap();
    }

    /// Both layouts' sessions in the folder are listed, with their titles or first prompts; a
    /// session no prompt was sent in, an archived one and another folder's are not.
    #[test]
    fn both_layouts_list_the_folder_s_saved_sessions() {
        let test = TestFolder::new("rules-grok-history");
        let root = test.join("grok home");
        let cwd = test.join("my project");
        let other = test.join("other");
        fs::create_dir_all(&cwd).unwrap();
        let path = cwd.to_string_lossy().into_owned();
        unified_session(
            &root,
            UNIFIED,
            json!({ "sessionId": UNIFIED, "createdAtMs": 1, "updatedAtMs": 2_000,
                    "title": "Remember the code word", "isArchived": false,
                    "workspacePaths": [path] }),
        );
        unified_session(
            &root,
            EMPTY,
            json!({ "sessionId": EMPTY, "createdAtMs": 1, "isArchived": false,
                    "workspacePaths": [path] }),
        );
        unified_session(
            &root,
            ELSEWHERE,
            json!({ "sessionId": ELSEWHERE, "updatedAtMs": 2, "title": "x",
                    "workspacePaths": [other.to_string_lossy()] }),
        );
        let store = root.join("sessions").join(encoded(&cwd));
        fs::create_dir_all(store.join(STABLE)).unwrap();
        fs::write(store.join(STABLE).join("chat_history.jsonl"), "{}\n").unwrap();
        let history = [
            json!({ "session_id": STABLE, "prompt": "Fix the build\nplease" }),
            json!({ "session_id": STABLE, "prompt": "later" }),
        ];
        let history: Vec<String> = history.iter().map(ToString::to_string).collect();
        fs::write(store.join("prompt_history.jsonl"), history.join("\n")).unwrap();

        let mut listed = list(&root, &Folder::new(&cwd, None)).unwrap();
        listed.sort_by(|one, other| one.id.cmp(&other.id));
        let found: Vec<(&str, Option<&str>)> = listed
            .iter()
            .map(|saved| (saved.id.as_str(), saved.title.as_deref()))
            .collect();
        assert_eq!(
            found,
            [
                (STABLE, Some("Fix the build")),
                (UNIFIED, Some("Remember the code word")),
            ]
        );
        assert_eq!(listed[1].modified_at, time(2_000));
        let one = list(&root, &Folder::new(&cwd, Some(UNIFIED))).unwrap();
        assert_eq!(one.len(), 1);
        assert!(
            list(&root, &Folder::new(&other, Some(UNIFIED)))
                .unwrap()
                .is_empty()
        );
    }

    /// A session is listed only once Grok Build saved it: in the newer layout with its
    /// `session.sqlite` and not archived, in the older with a `chat_history.jsonl` that holds
    /// something. Each session here has a title or a prompt, so only that check leaves it out.
    #[test]
    fn unsaved_and_archived_sessions_are_not_listed() {
        let test = TestFolder::new("rules-grok-history-filters");
        let root = test.join("home");
        let cwd = test.join("project");
        fs::create_dir_all(&cwd).unwrap();
        let path = cwd.to_string_lossy().into_owned();
        let listed = || {
            let mut ids: Vec<String> = list(&root, &Folder::new(&cwd, None))
                .unwrap()
                .into_iter()
                .map(|saved| saved.id)
                .collect();
            ids.sort();
            ids
        };
        let meta = |id: &str, archived: bool| {
            json!({ "sessionId": id, "updatedAtMs": 2, "title": "t", "isArchived": archived,
                    "workspacePaths": [path] })
        };
        unified_session(&root, UNIFIED, meta(UNIFIED, false));
        assert_eq!(listed(), [UNIFIED]);
        fs::remove_file(
            root.join("agent-host/sessions")
                .join(UNIFIED)
                .join("session.sqlite"),
        )
        .unwrap();
        assert!(listed().is_empty(), "no session.sqlite");

        unified_session(&root, EMPTY, meta(EMPTY, true));
        assert!(listed().is_empty(), "archived");

        let store = root.join("sessions").join(encoded(&cwd));
        fs::create_dir_all(store.join(STABLE)).unwrap();
        let history = store.join(STABLE).join("chat_history.jsonl");
        fs::write(&history, "").unwrap();
        let prompt = json!({ "session_id": STABLE, "prompt": "hello" });
        fs::write(store.join("prompt_history.jsonl"), prompt.to_string()).unwrap();
        assert!(listed().is_empty(), "an empty chat history");
        fs::write(&history, "{}\n").unwrap();
        assert_eq!(listed(), [STABLE]);
    }

    #[test]
    fn home_comes_from_its_variable_or_the_home_folder() {
        let folder = Path::new("/work");
        let home = Path::new("/home/me");
        let none = BTreeMap::new();
        assert_eq!(
            home_root(folder, Some(home), &none),
            Some(home.join(".grok"))
        );
        let set = BTreeMap::from([("GROK_HOME".to_string(), "/elsewhere".to_string())]);
        assert_eq!(
            home_root(folder, Some(home), &set),
            Some(PathBuf::from("/elsewhere"))
        );
    }

    /// Facade picks a new Grok Build session's ID and gives it with `-s`, so the run's session is
    /// known from its launch; a start without a session report picks none.
    #[test]
    fn a_grok_start_picks_its_session_id() {
        let start = |session: Option<&SessionReport<'_>>| {
            start(
                rule("grok"),
                &words(&["fix it"]),
                session,
                None,
                &BTreeMap::new(),
                PERSON,
            )
        };
        let report = report();
        let first = start(Some(&report));
        let id = first.new_session.clone().unwrap();
        assert_eq!(
            rule("grok").canonical_session_id(&id).as_deref(),
            Some(id.as_str())
        );
        assert_eq!(&id[14..15], "4", "a version 4 UUID: {id}");
        assert!(first.captures);
        assert_eq!(
            first.entries.session,
            facade_kernel::interface::tools::recover(rule("grok"), None, "facade-mcp", HOST)
                .entries
                .session
        );
        let resumed = resume(
            rule("grok"),
            &id,
            &[],
            Some(&report),
            None,
            &BTreeMap::new(),
            PERSON,
        )
        .unwrap();
        assert!(resumed.captures);
        assert_eq!(resumed.entries.session, first.entries.session);
        assert_eq!(
            first.command,
            words(&[
                "grok",
                "--permission-mode",
                "default",
                "--allow",
                "MCPTool(facade__*)",
                "-s",
                &id,
                "fix it",
            ])
        );
        assert!(
            first
                .notes
                .iter()
                .any(|note| note.contains("an ID assigned by Facade Framework")),
            "{:?}",
            first.notes
        );
        assert_ne!(start(Some(&report)).new_session, Some(id));
        let unreported = start(None);
        assert!(unreported.entries.session.is_none());
        assert_eq!(unreported.new_session, None);
        assert!(!unreported.command.iter().any(|arg| arg == "-s"));
    }

    /// LIFE-48: a Grok Build start whose words name its session passes no `-s` of Facade Framework's
    /// and records that session; words that name none get a new one.
    #[test]
    fn a_grok_start_records_the_session_its_words_name() {
        let id = "86da4482-2bae-4a45-b193-a5664c19826a";
        let start = |given: &[&str]| {
            start(
                rule("grok"),
                &words(given),
                Some(&report()),
                None,
                &BTreeMap::new(),
                PERSON,
            )
        };
        for given in [
            &["--resume", id][..],
            &["-r", id, "--restore-code"],
            &["--session-id", id],
            &["-s", id],
        ] {
            let launch = start(given);
            assert_eq!(launch.new_session.as_deref(), Some(id), "{given:?}");
            assert!(launch.captures);
            let own = launch.command.iter().filter(|word| *word == "-s").count();
            assert_eq!(own, usize::from(given[0] == "-s"), "{:?}", launch.command);
        }
        let fresh = start(&["fix it"]);
        assert_ne!(fresh.new_session.as_deref(), Some(id));
        assert!(fresh.command.iter().any(|word| word == "-s"));
    }

    /// LIFE-48: an ID that a Grok Build start's words give in capitals is recorded in lowercase, its
    /// one spelling, so that the run's session file reads back; the words keep it as written. Where
    /// options name the session more than once, the last names it.
    #[test]
    fn a_grok_start_records_the_session_its_words_name_in_its_one_spelling() {
        let id = "86da4482-2bae-4a45-b193-a5664c19826a";
        let other = "5b0e3f7c-9d2a-4c1e-8f6b-2a7d9e4c1b3f";
        let upper = id.to_ascii_uppercase();
        let start = |given: &[&str]| {
            start(
                rule("grok"),
                &words(given),
                Some(&report()),
                None,
                &BTreeMap::new(),
                PERSON,
            )
        };
        let named = start(&["--resume", &upper]);
        assert_eq!(named.new_session.as_deref(), Some(id));
        assert!(named.command.contains(&upper), "{:?}", named.command);
        let last = start(&["-s", other, "--session-id", &upper]);
        assert_eq!(last.new_session.as_deref(), Some(id));
        let home = facade_base::test_support::TestFolder::new("rules-grokspelling");
        let file = home.join(facade_kernel::interface::session::SESSION_FILE);
        let recorded = facade_kernel::interface::session::Reported::saved(
            named.new_session.as_deref().unwrap(),
        );
        facade_kernel::interface::session::write_session_file(&file, Some(&recorded)).unwrap();
        assert_eq!(
            facade_kernel::interface::session::read_session_file(crate::catalog(), &file),
            facade_kernel::interface::session::SessionFile::Session(id.into())
        );
    }

    /// START-64: a start's words keep all but the CLI's own choice of a session.
    #[test]
    fn a_session_the_words_choose_is_left_out_as_its_cli_reads_it() {
        replays("grok", &[(&["--resume", ID, "--restore-code"], &[])]);
    }

    /// START-64: a start prompt is left out in the form the CLI takes it, the words that are no
    /// option.
    #[test]
    fn a_start_prompt_is_left_out_in_the_form_its_cli_takes_it() {
        replays("grok", &[(&["Fix the bug", "and", "more"], &[])]);
    }
}
