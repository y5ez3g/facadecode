//! Builds hook commands, interprets session reports and prepares hook output. The driver interprets
//! CLI-specific events. The `facade hook` command handles input and output.

use std::io;
use std::path::{Path, PathBuf};

use facade_base::programs::program_name;
use facade_base::system::{SYSTEM, System};
use serde_json::Value;

use crate::interface::config::{
    decoded_powershell, encoded_powershell, powershell_word, shell_word,
};
use crate::interface::environment::{Role, background_job_variables, own_session_variable};
use crate::interface::history::is_uuid;
use crate::interface::session::{
    HookEvent, HookShell, Reported, RunStart, SESSION_FILE, SessionChange, is_one_absolute_path,
    write_session_file,
};
use crate::interface::{Catalog, Cli, Env, Profile};

/// The characters outside quotes that make a command more than plain words to a POSIX shell.
const POSIX_SYNTAX: &str = "\"$`;&|<>()*?[#~{";

/// The CLIs whose rules a hook reads. A hook is a process of its own, so each rule file it reads
/// costs the CLI that much time at every event.
#[derive(Clone, Copy)]
pub enum HookRules<'a> {
    /// The CLI that the hook's command names.
    Of(&'a Cli),
    /// Every CLI, for a command from an earlier version, which names none.
    Every(&'a Catalog),
}

impl<'a> HookRules<'a> {
    fn clis(&self) -> &[&'a Cli] {
        match self {
            Self::Of(cli) => std::slice::from_ref(cli),
            Self::Every(catalog) => catalog.clis(),
        }
    }

    /// The variables that mark a background job of the CLI's session.
    pub fn background_job_variables(&self) -> impl Iterator<Item = &str> {
        (self.clis().iter()).flat_map(|cli| background_job_variables(cli))
    }

    /// Reads a session change from `input` when `hook_event_name` is `SessionStart`. A valid
    /// `session_id` sets the session. A null or empty ID clears it. Uses `transcript_path` only if
    /// it is an absolute path on one line.
    pub fn session_start(&self, input: &[u8]) -> SessionChange {
        started_session(self, input).unwrap_or_default()
    }

    /// The `session-prompt` command names the CLI, so it consults only that CLI's driver. If the
    /// driver reports a valid ID and a transcript path for the main session in response to
    /// [`HookEvent::Prompt`], this method returns `SessionChange::Set` with the ID in the CLI's
    /// canonical form. Otherwise, it returns `SessionChange::Ignore`.
    pub fn session_prompt(&self, input: &[u8]) -> SessionChange {
        let Ok(input) = serde_json::from_slice(input) else {
            return SessionChange::Ignore;
        };
        (self.clis().iter())
            .find_map(|cli| prompted_session(cli, &input))
            .map_or(SessionChange::Ignore, SessionChange::Set)
    }

    /// Returns the first session change a driver reports for the title hook, or
    /// `SessionChange::Ignore` if none does.
    pub fn title(&self, input: &[u8]) -> SessionChange {
        (self.clis().iter())
            .map(|cli| cli.driver().on_hook(&HookEvent::Title { input }).session)
            .find(|change| *change != SessionChange::Ignore)
            .unwrap_or_default()
    }

    /// Whether all applicable rules are readable and every corresponding driver accepts `session`
    /// as the run's own ([`crate::interface::session::Session::owns_session`]).
    fn owns_session(&self, env: &Env, session: &str) -> bool {
        let readable = match self {
            Self::Of(_) => true,
            Self::Every(catalog) => catalog.broken().is_empty(),
        };
        readable
            && (self.clis().iter())
                .all(|cli| cli.driver().owns_session(cli.profile(), env, session))
    }
}

impl Cli {
    /// LIFE-48. Returns whether session reports must come from the run's own CLI process (see
    /// [`Self::is_hook_process`]).
    pub fn needs_hook_process(&self) -> bool {
        self.profile().session.report.parent_is_program
    }

    /// LIFE-48: whether this image is a root process for the shared native session hook. A
    /// configured executable, `managed`, also counts, so a nested copy of the managed program
    /// cannot report for its parent. This identifies CLI processes only; the caller compares their
    /// PID and birth identity.
    pub fn is_hook_process(&self, image: &Path, managed: &Path) -> bool {
        self.needs_hook_process()
            && (image == managed || program_name(image) == self.profile().program.name)
    }

    /// Formats `instructions` for the CLI's startup hook. Some CLIs require output even without
    /// instructions. `input` is `None` if the hook input is not JSON. `variable` reads the hook's
    /// environment.
    pub fn run_start_output(
        &self,
        input: Option<&Value>,
        instructions: Option<&str>,
        variable: impl Fn(&str) -> Option<String>,
    ) -> Option<String> {
        let own_session = own_session_variable(self).and_then(variable);
        let start = RunStart {
            input,
            own_session: own_session.as_deref(),
            instructions,
        };
        self.driver()
            .on_hook(&HookEvent::Instructions(&start))
            .output
    }

    /// Formats the CLI's approval response for a tool on the run's MCP server. `variable` reads the
    /// hook's environment.
    pub fn approval_output(
        &self,
        input: &Value,
        variable: impl Fn(&str) -> Option<String>,
    ) -> Option<String> {
        let server = self.profile().variables().name_of(Role::ApprovalServer);
        let server = server.and_then(variable);
        let event = HookEvent::Approve {
            input,
            server: server.as_deref(),
        };
        self.driver().on_hook(&event).output
    }
}

/// Updates the session file in `run`. The caller must first verify the run folder. `Clear` clears
/// the recorded session. `Set` calls `env` to read the environment and records the session only if
/// it belongs to the run. No other case calls `env`. The file stays unchanged on `Ignore`, a failed
/// ownership check or a write error.
pub fn save_session(
    rules: HookRules,
    run: &Path,
    change: &SessionChange,
    env: impl FnOnce() -> Env,
) -> io::Result<()> {
    let session = match change {
        SessionChange::Ignore => return Ok(()),
        SessionChange::Clear => None,
        SessionChange::Set(reported) if rules.owns_session(&env(), &reported.id) => Some(reported),
        SessionChange::Set(_) => return Ok(()),
    };
    write_session_file(&run.join(SESSION_FILE), session)
}

/// An argument of a Facade Framework hook. Encoded PowerShell writes both kinds as literals.
pub enum HookArg<'a> {
    /// A fixed word written as-is in the POSIX and cmd.exe forms.
    Word(&'a str),
    /// A word quoted in the POSIX and cmd.exe forms, such as a session file path.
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

/// Writes `<program> hook <event> <args> --home <home>` with `variables` set, in the form the CLI passes intact
/// to its shell. Unix takes POSIX words, and Windows the form in which the CLI runs that event's
/// command (`session.windows`).
pub fn hook_command<'a>(
    profile: &Profile,
    host: HookHost<'_>,
    event: &str,
    args: &[HookArg<'_>],
    variables: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> String {
    let shell = match SYSTEM {
        System::Unix => HookShell::Shell,
        System::Windows => profile.session.windows.shell(event),
    };
    let literal: fn(&str) -> String = match shell {
        HookShell::Encoded => powershell_word,
        HookShell::Verbatim => |word| format!("\"{word}\""),
        HookShell::Shell => shell_word,
    };
    let mut command: String = variables
        .into_iter()
        .map(|(name, value)| match shell {
            HookShell::Encoded => format!("$env:{name}={}; ", literal(value)),
            HookShell::Verbatim => format!("set \"{name}={value}\" && "),
            HookShell::Shell => format!("{name}={} ", literal(value)),
        })
        .collect();
    match shell {
        HookShell::Encoded => command.push_str("& "),
        HookShell::Verbatim => command.push('@'),
        HookShell::Shell => {}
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
            HookArg::Word(word) if shell != HookShell::Encoded => command.push_str(word),
            HookArg::Word(word) | HookArg::Literal(word) => command.push_str(&literal(word)),
        }
    }
    if shell != HookShell::Encoded {
        return command;
    }
    command.push_str("; exit $LASTEXITCODE");
    encoded_powershell(&command)
}

/// Parses any command format produced by [`hook_command`]. Returns one `NAME=value` word per
/// variable, followed by the program and its arguments. Returns `None` for unsupported shell
/// syntax.
pub fn hook_command_words(command: &str) -> Option<Vec<String>> {
    if let Some(words) = powershell_words(command) {
        return Some(words);
    }
    if command.starts_with("set \"") || command.starts_with('@') {
        cmd_words(command)
    } else {
        posix_words(command)
    }
}

/// START-16. A hook may report the previous session's transcript path, for example after `/clear`.
/// If the file stem and `id` are different UUIDs, replace the stem with `id` and keep the folder
/// and extension. Otherwise, keep the original path.
fn own_transcript(file: PathBuf, id: &str) -> PathBuf {
    let named = file.file_stem().and_then(|name| name.to_str());
    let another = named.is_some_and(|name| is_uuid(name) && !name.eq_ignore_ascii_case(id));
    if !another || !is_uuid(id) {
        return file;
    }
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

/// [`HookRules::session_start`]. None for input that says nothing.
fn started_session(rules: &HookRules, input: &[u8]) -> Option<SessionChange> {
    let input: Value = serde_json::from_slice(input).ok()?;
    if input.get("hook_event_name")?.as_str()? != "SessionStart" {
        return None;
    }
    let text = match input.get("session_id")? {
        Value::Null => "",
        Value::String(text) => text.as_str(),
        _ => return None,
    };
    if text.is_empty() {
        return Some(SessionChange::Clear);
    }
    let id = (rules.clis().iter()).find_map(|cli| cli.canonical_session_id(text))?;
    Some(SessionChange::Set(Reported {
        saved_in: hook_transcript(&input).map(|file| own_transcript(file, &id)),
        id,
    }))
}

/// [`HookRules::session_prompt`] for one CLI.
fn prompted_session(cli: &Cli, input: &Value) -> Option<Reported> {
    let event = HookEvent::Prompt { input };
    let SessionChange::Set(reported) = cli.driver().on_hook(&event).session else {
        return None;
    };
    Some(Reported {
        id: cli.canonical_session_id(&reported.id)?,
        saved_in: Some(reported.saved_in?),
    })
}

/// The words of an encoded PowerShell hook, including its optional home.
fn powershell_words(command: &str) -> Option<Vec<String>> {
    let script = decoded_powershell(command)?;
    let mut rest = script.strip_suffix("; exit $LASTEXITCODE")?;
    let mut words = Vec::new();
    if let Some(home) = rest.strip_prefix("$env:FACADE_HOME=") {
        rest = home;
        words.push(format!("FACADE_HOME={}", take_powershell_word(&mut rest)?));
        rest = rest.strip_prefix("; ")?;
    }
    rest = rest.strip_prefix("& ")?;
    loop {
        words.push(take_powershell_word(&mut rest)?);
        if rest.is_empty() {
            return Some(words);
        }
        rest = rest.strip_prefix(' ')?;
    }
}

/// The words a POSIX shell splits `command` into, where it is plain words, single quotes and
/// backslashes alone.
fn posix_words(command: &str) -> Option<Vec<String>> {
    /// The word being read, a new one where none is.
    fn word<'a>(words: &'a mut Vec<String>, in_word: &mut bool) -> &'a mut String {
        if !std::mem::replace(in_word, true) {
            words.push(String::new());
        }
        words.last_mut().expect("a word")
    }
    let mut words = Vec::new();
    let (mut in_word, mut quoted, mut escaped) = (false, false, false);
    for c in command.chars() {
        if quoted && c == '\'' {
            quoted = false;
        } else if quoted || escaped {
            escaped = false;
            word(&mut words, &mut in_word).push(c);
        } else if c == '\'' || c == '\\' {
            word(&mut words, &mut in_word);
            (quoted, escaped) = (c == '\'', c == '\\');
        } else if c.is_whitespace() {
            in_word = false;
        } else if POSIX_SYNTAX.contains(c) {
            return None;
        } else {
            word(&mut words, &mut in_word).push(c);
        }
    }
    (!quoted && !escaped).then_some(words)
}

/// The words of a Facade Framework cmd.exe hook: `set "NAME=value" && ` prefixes, then `@` and the
/// program in quotes, then plain or quoted words.
fn cmd_words(command: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut rest = command;
    while let Some(after) = rest.strip_prefix("set \"") {
        let (variable, after) = after.split_once("\" && ")?;
        words.push(variable.to_string());
        rest = after;
    }
    let mut chars = rest.strip_prefix('@')?.chars().peekable();
    loop {
        while chars.next_if(|c| *c == ' ').is_some() {}
        let Some(first) = chars.next() else {
            return Some(words);
        };
        let mut word = String::new();
        if first == '"' {
            loop {
                match chars.next()? {
                    '"' => break,
                    c => word.push(c),
                }
            }
            if chars.peek().is_some_and(|c| *c != ' ') {
                return None;
            }
        } else {
            word.push(first);
            while let Some(c) = chars.next_if(|c| *c != ' ') {
                word.push(c);
            }
            if !word.chars().all(is_plain_for_cmd) {
                return None;
            }
        }
        words.push(word);
    }
}

/// The characters a cmd.exe word may hold without quotes.
fn is_plain_for_cmd(c: char) -> bool {
    c.is_ascii_alphanumeric() || "._:/\\-".contains(c)
}

/// Reads one single-quoted PowerShell literal; doubled apostrophes are literal apostrophes.
fn take_powershell_word(rest: &mut &str) -> Option<String> {
    let quoted = rest.strip_prefix('\'')?;
    let mut chars = quoted.char_indices().peekable();
    let mut word = String::new();
    while let Some((index, ch)) = chars.next() {
        if ch != '\'' {
            word.push(ch);
        } else if chars.peek().is_some_and(|(_, next)| *next == '\'') {
            chars.next();
            word.push('\'');
        } else {
            *rest = &quoted[index + 1..];
            return Some(word);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde_json::json;

    use super::*;
    use crate::interface::launch::Launch;
    use crate::interface::project::Project;
    use crate::interface::reading::Reading;
    use crate::interface::session::{HookOutcome, Session};
    use crate::interface::{Program, Registration};
    use crate::test_support::profile_json;

    const ID: &str = "86da4482-2bae-4a45-b193-a5664c19826a";

    /// Knows titles and sessions of its own.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Titled {}

    impl Program for Titled {}

    impl Launch for Titled {}

    impl Project for Titled {}

    impl Reading for Titled {}

    impl Session for Titled {
        fn owns_session(&self, _: &Profile, _: &Env, session: &str) -> bool {
            session == ID
        }

        fn on_hook(&self, event: &HookEvent) -> HookOutcome {
            let session = match event {
                HookEvent::Title { input: b"" } => SessionChange::Clear,
                HookEvent::Title { input: b"mine" } => SessionChange::Set(Reported::saved(ID)),
                _ => SessionChange::Ignore,
            };
            HookOutcome {
                session,
                output: None,
            }
        }
    }

    /// Reports the session that a submitted prompt's input names, saved where the input says.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Prompted {}

    impl Program for Prompted {}

    impl Launch for Prompted {}

    impl Project for Prompted {}

    impl Reading for Prompted {}

    impl Session for Prompted {
        fn on_hook(&self, event: &HookEvent) -> HookOutcome {
            let HookEvent::Prompt { input } = event else {
                return HookOutcome::default();
            };
            let session = SessionChange::Set(Reported {
                id: input["session"].as_str().unwrap_or_default().into(),
                saved_in: input["saved"].as_str().map(PathBuf::from),
            });
            HookOutcome {
                session,
                output: None,
            }
        }
    }

    const PLAIN: &str = r#"{
        "format": 1,
        "catalog": { "cli": "plain", "display_name": "Plain", "order": 1 },
        "program": { "name": "plain" }, "launch": { "arguments": { "reserved": [] } },
        "project": {}, "mcp": {}, "session": { "capture": "none" }, "typing": {}, "reading": {}
    }"#;

    const TITLED: &str = r#"{
        "format": 1,
        "catalog": { "cli": "titled", "display_name": "Titled", "order": 2 },
        "program": { "name": "titled" }, "launch": { "arguments": { "reserved": [] } },
        "project": {}, "mcp": {}, "session": { "capture": "none", "windows": {
            "hook": "verbatim", "events": { "title": "encoded" } } },
        "typing": {}, "reading": {}
    }"#;

    static CATALOG: Catalog = Catalog::new(&[
        Registration::rule_only("plain", PLAIN),
        Registration::new::<Titled>("titled", TITLED),
    ]);

    #[test]
    fn a_session_is_the_run_s_own_only_where_no_cli_denies_it() {
        let every = HookRules::Every(&CATALOG);
        assert!(every.owns_session(&Env::new(), ID));
        assert!(!every.owns_session(&Env::new(), "ses_other"));
    }

    /// START-17: a hook that names its CLI takes that CLI's word alone, for the session's owner and
    /// the ID's form.
    #[test]
    fn start_17_a_hook_that_names_its_cli_goes_by_that_cli_s_rule() {
        let plain = HookRules::Of(CATALOG.get("plain").unwrap().unwrap());
        assert!(plain.owns_session(&Env::new(), "ses_other"));
        let titled = HookRules::Of(CATALOG.get("titled").unwrap().unwrap());
        assert!(!titled.owns_session(&Env::new(), "ses_other"));
        assert_eq!(plain.title(b"mine"), SessionChange::Ignore);
        assert_ne!(titled.title(b"mine"), SessionChange::Ignore);
    }

    #[test]
    fn no_session_is_the_run_s_own_where_a_rule_cannot_be_read() {
        static BROKEN: Catalog = Catalog::new(&[
            Registration::new::<Titled>("titled", TITLED),
            Registration::rule_only("broken", "{"),
        ]);
        assert!(BROKEN.get("titled").unwrap().is_some());
        assert!(!HookRules::Every(&BROKEN).owns_session(&Env::new(), ID));
    }

    #[test]
    fn only_a_session_start_with_a_uuid_or_no_session_is_written() {
        let hook = |input: &str| HookRules::Every(&CATALOG).session_start(input.as_bytes());
        // An absolute path on this system.
        let transcript = match SYSTEM {
            System::Unix => "/x",
            System::Windows => "C:/x",
        };
        assert_eq!(
            hook(&format!(
                r#"{{"hook_event_name":"SessionStart","session_id":"{}","transcript_path":"{transcript}","cwd":"/w"}}"#,
                ID.to_uppercase()
            )),
            SessionChange::Set(Reported {
                id: ID.into(),
                saved_in: Some(transcript.into())
            })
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
            let input = json!({
                "hook_event_name": "SessionStart", "session_id": ID,
                "transcript_path": format!("{transcript}/{named}"),
            });
            let saved_in = Path::new(transcript).join(kept);
            assert_eq!(
                hook(&input.to_string()),
                SessionChange::Set(Reported {
                    id: ID.into(),
                    saved_in: Some(saved_in)
                }),
                "{named}"
            );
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
            r#"{"hook_event_name":"SessionStart","session_id":"not-a-uuid"}"#.to_string(),
            r#"{"hook_event_name":"SessionStart","session_id":7}"#.to_string(),
            "not json".to_string(),
        ] {
            assert_eq!(hook(&ignored), SessionChange::Ignore, "{ignored}");
        }
    }

    /// START-16. A submitted prompt's hook reports a session in one of its CLI's own forms, in its
    /// one spelling, with the transcript it is saved in. An ID in another form, as a UUID for a CLI
    /// whose IDs have a prefix, or a session not saved yet, reports none.
    #[test]
    fn a_prompt_reports_a_session_in_its_cli_s_own_forms() {
        let words = json!({ "session": { "id": [{ "prefixed_word": "w_" }] } });
        let clis = [("uuids", json!({})), ("words", words)];
        let registered = clis.map(|(cli, mut more)| {
            if cli == "words" {
                more["catalog"] = json!({ "order": 2 });
            }
            Registration::new::<Prompted>(cli, profile_json(cli, &more).to_string().leak())
        });
        let catalog = Catalog::new(registered.to_vec().leak());
        let [uuids, words] = ["uuids", "words"].map(|cli| catalog.get(cli).unwrap().unwrap());
        let saved = "/history/session.jsonl";
        let prompt = |cli: &Cli, session: &str, saved: Option<&str>| {
            let input = json!({ "session": session, "saved": saved });
            HookRules::Of(cli).session_prompt(input.to_string().as_bytes())
        };
        let reported = |id: &str| {
            SessionChange::Set(Reported {
                id: id.into(),
                saved_in: Some(saved.into()),
            })
        };
        let upper = ID.to_ascii_uppercase();
        assert_eq!(prompt(uuids, &upper, Some(saved)), reported(ID));
        assert_eq!(prompt(words, "w_7aB", Some(saved)), reported("w_7aB"));
        assert_eq!(prompt(words, ID, Some(saved)), SessionChange::Ignore);
        assert_eq!(prompt(uuids, "w_7aB", Some(saved)), SessionChange::Ignore);
        assert_eq!(prompt(words, "w_7aB", None), SessionChange::Ignore);
    }

    #[test]
    fn the_first_cli_that_knows_a_title_answers_for_its_session() {
        assert_eq!(HookRules::Every(&CATALOG).title(b""), SessionChange::Clear);
        assert!(
            matches!(HookRules::Every(&CATALOG).title(b"mine"), SessionChange::Set(found) if found.id == ID)
        );
        assert_eq!(
            HookRules::Every(&CATALOG).title(b"other"),
            SessionChange::Ignore
        );
    }

    #[test]
    fn a_hook_runs_in_the_form_its_event_takes_on_windows() {
        let windows = |cli: &str, event| {
            let cli = CATALOG.get(cli).unwrap().unwrap();
            cli.profile().session.windows.shell(event)
        };
        assert_eq!(windows("titled", "instructions"), HookShell::Verbatim);
        assert_eq!(windows("titled", "title"), HookShell::Encoded);
        assert_eq!(windows("plain", "title"), HookShell::Encoded);
    }
}
