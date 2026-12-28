//! Builds CLI hook commands, reads standard `SessionStart` events and saves session changes in the
//! run folder. Each CLI's driver interprets its other hooks. `facade hook` handles input and
//! output.

use std::io;
use std::path::{Path, PathBuf};

use facade_base::process::ProcessIdentity;
use facade_base::system::{SYSTEM, System};
use serde_json::Value;

use crate::interface::config::{encoded_powershell, powershell_word, shell_word};
use crate::interface::history::{is_uuid, uuid};
use crate::interface::session::{
    Reported, SESSION_FILE, SessionChange, is_one_absolute_path, write_session_file,
};
use crate::interface::{Cli, Env};

/// A hook of the CLI's that ran `facade hook`.
pub struct Hook<'a> {
    /// The event named in the hook command, such as `session-start`.
    pub event: &'a str,
    /// Whether the hook command names the CLI. Hook commands from 0.1.0 or 0.1.1 may omit the CLI's
    /// name (START-17).
    pub names_cli: bool,
    /// The bytes the CLI wrote to the hook's standard input.
    pub input: &'a [u8],
    /// The hook's environment.
    pub env: &'a Env,
    /// The run folder, or `None` if the hook found no run.
    pub folder: Option<&'a Path>,
    /// A function that reads the identity of the CLI process from the daemon's record for this run.
    pub run_process: &'a dyn Fn() -> Option<ProcessIdentity>,
    /// The run's managed instructions, or `None` if the hook command does not request them or the
    /// file cannot be read.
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

/// Reads a session change from a `session-start` hook when `hook_event_name` is `SessionStart`. A
/// nonempty `session_id` sets the session. A null or empty ID clears it. The hook uses
/// `transcript_path` only if it is an absolute path on one line.
pub fn session_start(hook: &Hook<'_>) -> HookOutcome {
    let session = match hook.event {
        "session-start" => started_session(hook.input).unwrap_or_default(),
        _ => SessionChange::Ignore,
    };
    HookOutcome {
        session,
        output: None,
    }
}

/// Updates the session file in the run folder `run`. The caller must verify the folder first.
/// `Clear` clears the recorded session. `Set` records the session with its ID in canonical form.
/// The file stays unchanged if the change is `Ignore`, the write fails or the driver does not
/// recognize the session ID.
pub fn save_session(cli: &Cli, run: &Path, change: &SessionChange) -> io::Result<()> {
    let session = match change {
        SessionChange::Ignore => return Ok(()),
        SessionChange::Clear => None,
        SessionChange::Set(Reported { id, saved_in }) => {
            let Some(id) = cli.canonical_session_id(id) else {
                return Ok(());
            };
            let saved_in = saved_in.clone();
            Some(Reported { id, saved_in })
        }
    };
    write_session_file(&run.join(SESSION_FILE), session.as_ref())
}

/// An argument of a Facade Framework hook. Encoded PowerShell writes both kinds as literals.
pub enum HookArg<'a> {
    /// A fixed word written without quotes in a POSIX shell command.
    Word(&'a str),
    /// A word that needs quoting in a POSIX shell command, such as the path to a session file.
    Literal(&'a str),
}

/// The `facade` program that hooks run, and the Facade home that their commands name.
#[derive(Clone, Copy, Debug)]
pub struct HookHost<'a> {
    /// The path to the `facade` program.
    pub facade: &'a str,
    /// START-67: the home of the run. None writes the command as versions before 0.1.2 did, to
    /// recognize what they left in a project.
    pub home: Option<&'a str>,
}

/// Builds `<program> hook <event> <args>` with `variables` set and appends `--home <home>` if
/// `host` specifies a home. Uses a POSIX shell command on Unix and an encoded PowerShell script on
/// Windows.
pub fn hook_command<'a>(
    host: HookHost<'_>,
    event: &str,
    args: &[HookArg<'_>],
    variables: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> String {
    let encoded = SYSTEM == System::Windows;
    let literal: fn(&str) -> String = if encoded { powershell_word } else { shell_word };
    let mut command = String::new();
    for (name, value) in variables {
        command.push_str(&match literal(value) {
            value if encoded => format!("$env:{name}={value}; "),
            value => format!("{name}={value} "),
        });
    }
    if encoded {
        command.push_str("& ");
    }
    command.push_str(&literal(host.facade));
    let home = (host.home).map(|home| [HookArg::Word("--home"), HookArg::Literal(home)]);
    for arg in [HookArg::Word("hook"), HookArg::Word(event)]
        .iter()
        .chain(args)
        .chain(home.iter().flatten())
    {
        command.push(' ');
        match arg {
            HookArg::Word(word) if !encoded => command.push_str(word),
            HookArg::Word(word) | HookArg::Literal(word) => command.push_str(&literal(word)),
        }
    }
    if !encoded {
        return command;
    }
    command.push_str("; exit $LASTEXITCODE");
    encoded_powershell(&command)
}

/// Corrects a transcript path that still names the previous session, for example after `/clear`
/// (START-16). If the file stem and `id` are different UUIDs, the lowercase `id` replaces the stem.
/// The folder and extension stay the same. Otherwise, the function returns the original path.
fn own_transcript(file: PathBuf, id: &str) -> PathBuf {
    let named = file.file_stem().and_then(|name| name.to_str());
    let another = named.is_some_and(|name| is_uuid(name) && !name.eq_ignore_ascii_case(id));
    let Some(id) = uuid(id).filter(|_| another) else {
        return file;
    };
    let mut own = file.with_file_name(id);
    if let Some(extension) = file.extension() {
        own.set_extension(extension);
    }
    own
}

/// The absolute one-line path where a hook's `input` says the session is kept.
pub fn hook_transcript(input: &Value) -> Option<PathBuf> {
    input
        .get("transcript_path")
        .and_then(|path| path.as_str())
        .filter(|path| is_one_absolute_path(path))
        .map(PathBuf::from)
}

/// Parses the session change in `input` for [`session_start`]. Returns `None` if the input contains
/// no valid `SessionStart` report.
fn started_session(input: &[u8]) -> Option<SessionChange> {
    let input: Value = serde_json::from_slice(input).ok()?;
    if input.get("hook_event_name")?.as_str()? != "SessionStart" {
        return None;
    }
    let id = match input.get("session_id")? {
        Value::Null => "",
        Value::String(id) => id.as_str(),
        _ => return None,
    };
    if id.is_empty() {
        return Some(SessionChange::Clear);
    }
    Some(SessionChange::Set(Reported {
        id: id.into(),
        saved_in: hook_transcript(&input).map(|file| own_transcript(file, id)),
    }))
}

#[cfg(test)]
mod tests {
    use facade_base::model::error::ErrorBody;
    use facade_base::test_support::TestFolder;
    use serde::Deserialize;
    use serde_json::json;

    use super::*;
    use crate::interface::history::{History, SavedSession};
    use crate::interface::launch::{Launch, LaunchPlan, Run};
    use crate::interface::reading::Reading;
    use crate::interface::session::Session;
    use crate::interface::tools::Tools;
    use crate::interface::{Catalog, Program, Registration};
    use crate::test_support::{catalog, profile_json, rule_only};

    const ID: &str = "86da4482-2bae-4a45-b193-a5664c19826a";

    /// Returns the result of passing `event` and `input` to the driver for `cli` without a run
    /// folder.
    fn outcome(cli: &Cli, event: &str, input: &str) -> HookOutcome {
        cli.on_hook(&Hook {
            event,
            names_cli: true,
            input: input.as_bytes(),
            env: &Env::new(),
            folder: None,
            run_process: &|| None,
            instructions: None,
        })
    }

    /// A test driver that reports the session ID in its title hook's input.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Titled {}

    impl Program for Titled {}

    impl Launch for Titled {
        fn prepare(&self, _: &Run, _: &mut LaunchPlan) -> Result<(), ErrorBody> {
            Ok(())
        }
    }

    impl Tools for Titled {
        fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
            let session = match (hook.event, std::str::from_utf8(hook.input)) {
                ("title", Ok(id)) => SessionChange::Set(Reported::saved(id)),
                _ => SessionChange::Ignore,
            };
            HookOutcome {
                session,
                output: None,
            }
        }
    }

    impl Reading for Titled {}

    impl Session for Titled {
        fn canonical_id(&self, text: &str) -> Option<String> {
            text.starts_with("w_").then(|| text.to_owned())
        }

        fn history(&self, _: &History) -> Result<Vec<SavedSession>, ErrorBody> {
            Ok(Vec::new())
        }
    }

    /// Builds a catalog with two CLIs. `plain` uses the default driver and `titled` uses the test
    /// driver.
    fn plain_and_titled() -> Catalog {
        let plain = profile_json("plain", &json!({})).to_string().leak();
        let more = json!({ "catalog": { "order": 2 } });
        let titled = profile_json("titled", &more).to_string().leak();
        let registered = vec![
            rule_only("plain", plain),
            Registration::new::<Titled>("titled", titled),
        ];
        Catalog::new(registered.leak())
    }

    /// Checks that a hook naming a CLI uses only that CLI's driver to interpret the event and only
    /// that CLI's rules to validate the session ID (START-17).
    #[test]
    fn start_17_a_hook_that_names_its_cli_goes_by_that_cli_s_rule() {
        let catalog = plain_and_titled();
        let [plain, titled] = ["plain", "titled"].map(|cli| catalog.get(cli).unwrap().unwrap());
        assert_eq!(outcome(plain, "title", "w_7aB"), HookOutcome::default());
        let change = outcome(titled, "title", "w_7aB").session;
        assert_eq!(change, SessionChange::Set(Reported::saved("w_7aB")));
        let run = TestFolder::new("hook-cli-rule");
        save_session(plain, &run, &change).unwrap();
        assert!(!run.join(SESSION_FILE).exists(), "another CLI's ID");
        save_session(titled, &run, &change).unwrap();
        assert_eq!(
            std::fs::read_to_string(run.join(SESSION_FILE)).unwrap(),
            "w_7aB\n"
        );
    }

    #[test]
    fn only_a_session_start_that_names_a_session_or_none_changes_it() {
        let catalog = catalog(&[("plain", json!({}))]);
        let plain = catalog.get("plain").unwrap().unwrap();
        let hook = |input: &str| outcome(plain, "session-start", input).session;
        // An absolute path on this system.
        let transcript = match SYSTEM {
            System::Unix => "/x",
            System::Windows => "C:/x",
        };
        let started = format!(
            r#"{{"hook_event_name":"SessionStart","session_id":"{ID}","transcript_path":"{transcript}","cwd":"/w"}}"#
        );
        assert_eq!(
            hook(&started),
            SessionChange::Set(Reported {
                id: ID.into(),
                saved_in: Some(transcript.into())
            })
        );
        assert_eq!(
            outcome(plain, "session-prompt", &started),
            HookOutcome::default(),
            "another event"
        );
        for transcript in [r#""relative/x""#, r#""""#, "7", r#""/a\nb""#] {
            let input = format!(
                r#"{{"hook_event_name":"SessionStart","session_id":"{ID}","transcript_path":{transcript}}}"#
            );
            assert_eq!(
                hook(&input),
                SessionChange::Set(Reported::saved(ID)),
                "{input}: only an absolute path on one line names the file"
            );
        }
        // Beside a file named for another session, this one has a file of its own (START-16).
        let another = "96da4482-2bae-4a45-b193-a5664c19826b";
        for (named, kept) in [
            (format!("{another}.jsonl"), format!("{ID}.jsonl")),
            (
                format!("{}.jsonl", ID.to_uppercase()),
                format!("{}.jsonl", ID.to_uppercase()),
            ),
            (
                format!("{another}/events.jsonl"),
                format!("{another}/events.jsonl"),
            ),
            (
                format!("rollout-{another}.jsonl"),
                format!("rollout-{another}.jsonl"),
            ),
        ] {
            for id in [ID.to_string(), ID.to_uppercase()] {
                let input = json!({
                    "hook_event_name": "SessionStart", "session_id": id,
                    "transcript_path": format!("{transcript}/{named}"),
                });
                let saved_in = Some(Path::new(transcript).join(&kept));
                assert_eq!(
                    hook(&input.to_string()),
                    SessionChange::Set(Reported { id, saved_in }),
                    "{named}"
                );
            }
        }
        assert_eq!(
            hook(r#"{"hook_event_name":"SessionStart","session_id":null}"#),
            SessionChange::Clear
        );
        assert_eq!(
            hook(r#"{"hook_event_name":"SessionStart","session_id":""}"#),
            SessionChange::Clear
        );
        for ignored in [
            r#"{"hook_event_name":"SessionStart"}"#.to_string(),
            format!(r#"{{"hook_event_name":"Stop","session_id":"{ID}"}}"#),
            format!(r#"{{"session_id":"{ID}"}}"#),
            r#"{"hook_event_name":"SessionStart","session_id":7}"#.to_string(),
            "not json".to_string(),
        ] {
            assert_eq!(hook(&ignored), SessionChange::Ignore, "{ignored}");
        }
    }

    /// Checks that the session file records the canonical ID and transcript path (START-16). An ID
    /// in an unsupported format, such as a bare UUID for a CLI that requires a prefix, leaves the
    /// file unchanged. Clearing the session empties the file.
    #[test]
    fn a_session_is_recorded_in_its_cli_s_own_forms() {
        let catalog = plain_and_titled();
        let [plain, titled] = ["plain", "titled"].map(|cli| catalog.get(cli).unwrap().unwrap());
        let run = TestFolder::new("hook-session-forms");
        let file = run.join(SESSION_FILE);
        let transcript = match SYSTEM {
            System::Unix => "/history/session.jsonl",
            System::Windows => r"C:\history\session.jsonl",
        };
        let recorded = |cli: &Cli, id: &str| {
            std::fs::write(&file, "before").unwrap();
            let reported = Reported {
                id: id.into(),
                saved_in: Some(transcript.into()),
            };
            save_session(cli, &run, &SessionChange::Set(reported)).unwrap();
            std::fs::read_to_string(&file).unwrap()
        };
        assert_eq!(
            recorded(plain, &ID.to_uppercase()),
            format!("{ID}\n{transcript}\n")
        );
        assert_eq!(recorded(titled, "w_7aB"), format!("w_7aB\n{transcript}\n"));
        assert_eq!(recorded(titled, ID), "before");
        assert_eq!(recorded(plain, "w_7aB"), "before");
        save_session(plain, &run, &SessionChange::Ignore).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "before");
        save_session(plain, &run, &SessionChange::Clear).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
    }
}
