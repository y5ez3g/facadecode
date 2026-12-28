//! Handles Muse Code's hooks and checks whether a relay belongs to the run. The same hooks run for
//! subagents, so `MUSE_SESSION_ID` identifies the run's own session.

use std::sync::LazyLock;

use facade_base::model::error::ErrorBody;
use facade_base::process::{environment, started_at};
use facade_base::system::env_var;
use facade_base::texts::tools::DEFINITIONS;
use facade_kernel::interface::history::uuid;
use facade_kernel::interface::hooks::{Hook, HookOutcome, session_start};
use facade_kernel::interface::mcp::SERVER;
use facade_kernel::interface::session::SessionChange;
use facade_kernel::interface::tools::{NativeRelay, RelayOwner, Tools};
use serde_json::{Value, json};

use super::session::has_session_open;
use super::{Driver, MANAGED_ALIAS, MANAGED_SERVER};

/// The environment variable that identifies the run's own session to Muse Code's hooks and MCP
/// servers.
const SESSION_VARIABLE: &str = "MUSE_SESSION_ID";

// A run of Muse Code writes nothing into the person's projects or configuration.
impl Tools for Driver {
    fn on_hook(&self, hook: &Hook<'_>) -> HookOutcome {
        match hook.event {
            "session-start" | "instructions" => HookOutcome {
                session: own_session(hook),
                output: run_start(hook),
            },
            "approve" => HookOutcome {
                output: serde_json::from_slice(hook.input)
                    .ok()
                    .and_then(|input| approval(&input, env_var(hook.env, MANAGED_SERVER))),
                ..HookOutcome::default()
            },
            _ => HookOutcome::default(),
        }
    }

    /// Checks the session ID in the relay's environment. The recorded ID must be a canonical UUID.
    /// Until Muse Code reports the run's session, the driver accepts a relay only if the run's CLI
    /// process has that session open.
    fn relay_owner(&self, relay: &NativeRelay<'_>) -> Result<RelayOwner, ErrorBody> {
        if !relay.helpers.is_empty() {
            return Ok(RelayOwner::Other);
        }
        let env = environment(relay.relay).ok().flatten();
        let named = (env.as_ref()).and_then(|env| env_var(env, SESSION_VARIABLE));
        let own = match (named, relay.session) {
            (Some(named), Some(session)) => {
                named == session && uuid(session).as_deref() == Some(session)
            }
            (Some(named), None) => opened_by_the_run(relay, named)?,
            (None, _) => false,
        };
        Ok(if own {
            RelayOwner::Run
        } else {
            RelayOwner::OtherSession
        })
    }
}

/// Whether the run's CLI has `session` open.
fn opened_by_the_run(relay: &NativeRelay<'_>, session: &str) -> Result<bool, ErrorBody> {
    let Some(env) = environment(relay.cli).ok().flatten() else {
        return Ok(false);
    };
    let Some(started) = started_at(relay.cli).ok().flatten() else {
        return Ok(false);
    };
    has_session_open(relay.folder, &env, session, relay.cli.pid, started)
}

/// Returns the session change reported by `hook` unless a nonempty `MUSE_SESSION_ID` identifies a
/// different session. A request to clear the session still applies.
fn own_session(hook: &Hook<'_>) -> SessionChange {
    let change = session_start(hook).session;
    let own = env_var(hook.env, SESSION_VARIABLE).filter(|own| !own.is_empty());
    match &change {
        SessionChange::Set(reported)
            if own.is_some_and(|own| uuid(&reported.id).as_deref() != Some(own)) =>
        {
            SessionChange::Ignore
        }
        _ => change,
    }
}

/// The run's instructions, for the session start of the run's own session.
fn run_start(hook: &Hook<'_>) -> Option<String> {
    let input: Value = serde_json::from_slice(hook.input).ok()?;
    let own = env_var(hook.env, SESSION_VARIABLE)?;
    if input["hook_event_name"] != "SessionStart" || input["session_id"] != own {
        return None;
    }
    hook.instructions.map(session_start_context)
}

/// The JSON of a session-start hook that gives the model `context`.
fn session_start_context(context: &str) -> String {
    json!({
        "hookSpecificOutput": { "hookEventName": "SessionStart", "additionalContext": context },
    })
    .to_string()
}

// Muse Code's hooks approve the tools of the run's Facade Framework server and, where that server
// took another name, block the other installation's.

/// The reply to the hook `input`: approval for a tool of the run's server and, where that server
/// took another name, a block on the other installation's tool that names the run's instead.
fn approval(input: &Value, managed_server: Option<&str>) -> Option<String> {
    let name = managed_server.filter(|name| {
        *name == MANAGED_ALIAS
            || name
                .strip_prefix(MANAGED_ALIAS)
                .and_then(|tail| tail.strip_prefix('_'))
                .is_some_and(|suffix| {
                    !suffix.is_empty() && suffix.bytes().all(|ch| ch.is_ascii_digit())
                })
    });
    if managed_server.is_some() && name.is_none() {
        return None;
    }
    let current = name.unwrap_or(SERVER);
    let registered = input["tool_name"].as_str()?;
    match input["hook_event_name"].as_str()? {
        "PreToolUse" if name.is_some() => {
            let tool = registered_facade_tool(registered, SERVER)?;
            let reason =
                format!("Use mcp__{current}__{tool} for this run's Facade Framework installation.");
            Some(json!({ "decision": "block", "reason": reason }).to_string())
        }
        "PermissionRequest" if registered_facade_tool(registered, current).is_some() => Some(
            json!({
                "hookSpecificOutput": {
                    "hookEventName": "PermissionRequest", "decision": { "behavior": "allow" },
                },
            })
            .to_string(),
        ),
        _ => None,
    }
}

fn registered_facade_tool(registered: &str, server: &str) -> Option<&'static str> {
    // These server names have no double underscore or trailing underscore. A tool name with
    // either a leading underscore or another double underscore would make the boundary ambiguous.
    static TOOLS: LazyLock<Vec<Value>> = LazyLock::new(|| {
        serde_json::from_str(DEFINITIONS).expect("Facade's MCP tool definitions are JSON")
    });
    TOOLS
        .iter()
        .filter_map(|definition| definition["name"].as_str())
        .find(|tool| {
            !tool.starts_with('_')
                && !tool.contains("__")
                && registered == format!("mcp__{server}__{tool}")
        })
}

// The person's settings can contain arbitrary commands. The parser recognizes the hook commands
// Facade Framework writes there.

/// The command prefix that [`encoded_powershell`](facade_base::programs::encoded_powershell) puts
/// before the encoded script.
const ENCODED_POWERSHELL: &str = "powershell.exe -NoProfile -NonInteractive -EncodedCommand ";

/// The characters outside quotes that make a command more than plain words to a POSIX shell.
const POSIX_SYNTAX: &str = "\"$`;&|<>()*?[#~{";

/// Parses a hook command that Facade Framework wrote as a POSIX shell command, a `cmd.exe` command
/// or an encoded PowerShell script. Returns one `NAME=value` word per variable, followed by the
/// program and its arguments. Returns `None` for unsupported shell syntax.
pub(super) fn hook_command_words(command: &str) -> Option<Vec<String>> {
    if let Some(words) = powershell_words(command) {
        return Some(words);
    }
    if command.starts_with("set \"") || command.starts_with('@') {
        cmd_words(command)
    } else {
        posix_words(command)
    }
}

/// Decodes the PowerShell script in `command`. Returns `None` if the command is not in the expected
/// format or the script cannot be decoded.
fn decoded_powershell(command: &str) -> Option<String> {
    let encoded = command.strip_prefix(ENCODED_POWERSHELL)?;
    let bytes = facade_base::base64::decode(encoded).ok()?;
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let units: Vec<u16> = pairs.iter().copied().map(u16::from_le_bytes).collect();
    String::from_utf16(&units).ok()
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
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::time::{SystemTime, UNIX_EPOCH};

    use facade_base::process::{ProcessIdentity, birth};
    use facade_base::programs::encoded_powershell;
    use facade_kernel::interface::session::Reported;

    use super::*;
    use crate::test_support::{ID, built_in, on_hook, own_process, relay_owner, scratch, write};

    /// Returns what the approval hook prints for `input`. `server` gives the run's alternate MCP
    /// server name, if any.
    fn approval_output(input: &Value, server: Option<&str>) -> Option<String> {
        let variables: Vec<_> = server
            .map(|name| (MANAGED_SERVER, name))
            .into_iter()
            .collect();
        on_hook("muse", "approve", &input.to_string(), &variables).output
    }

    #[test]
    fn muse_guards_a_foreign_facade_tool_and_approves_the_run_server() {
        let output = |event, tool, server| {
            approval_output(
                &json!({ "hook_event_name": event, "tool_name": tool }),
                server,
            )
        };
        let current = Some("facade_managed_2");
        let approved = output(
            "PermissionRequest",
            "mcp__facade_managed_2__send_message",
            current,
        );
        assert!(approved.unwrap().contains("allow"));
        assert!(output("PermissionRequest", "mcp__facade__send_message", current).is_none());
        let denied = output("PreToolUse", "mcp__facade__send_message", current).unwrap();
        assert!(denied.contains("block") && denied.contains("mcp__facade_managed_2__send_message"));
        assert!(output("PreToolUse", "mcp__facade_managed_2__send_message", current).is_none());
        assert!(output("PreToolUse", "mcp__other__send_message", current).is_none());
        assert!(output("PreToolUse", "mcp__facade__send_message", None).is_none());
        assert!(output("PermissionRequest", "mcp__facade__send_message", None).is_some());
    }

    /// Muse Code's hook blocks the other installation's tool in Muse Code's own reply, which names the
    /// run's tool instead.
    #[test]
    fn muse_blocks_the_other_installation_s_tool_in_its_own_reply() {
        let input =
            json!({ "hook_event_name": "PreToolUse", "tool_name": "mcp__facade__send_message" });
        assert_eq!(
            approval_output(&input, Some("facade_managed")),
            Some(
                json!({
                    "decision": "block",
                    "reason": "Use mcp__facade_managed__send_message for this run's Facade Framework \
                               installation.",
                })
                .to_string()
            )
        );
    }

    #[test]
    fn muse_leaves_unrelated_registered_tools_to_native_permissions() {
        for (event, tool, server) in [
            (
                "PermissionRequest",
                "mcp__facade_managed_2__notes__lookup",
                Some("facade_managed_2"),
            ),
            ("PermissionRequest", "mcp__facade__notes__lookup", None),
            (
                "PreToolUse",
                "mcp__facade__notes__lookup",
                Some("facade_managed_2"),
            ),
            (
                "PermissionRequest",
                "mcp__facade_managed_2__lookup",
                Some("facade_managed_2"),
            ),
            (
                "PermissionRequest",
                "mcp__facade__send_message",
                Some("unrecognized_server"),
            ),
        ] {
            let input = json!({ "hook_event_name": event, "tool_name": tool });
            assert!(
                approval_output(&input, server).is_none(),
                "{event} for {tool} must use Muse's own approval flow"
            );
        }
    }

    /// Checks that a hook ignores a subagent's session ID when `MUSE_SESSION_ID` identifies the
    /// run's own session. An empty session ID still clears the recorded session (START-17).
    #[test]
    fn a_hook_reports_only_the_run_s_own_session() {
        const OTHER: &str = "96da4482-2bae-4a45-b193-a5664c19826a";
        let reports = |session: &str, own: &[(&str, &str)]| {
            let input = json!({ "hook_event_name": "SessionStart", "session_id": session });
            on_hook("muse", "session-start", &input.to_string(), own).session
        };
        let set = |id: &str| SessionChange::Set(Reported::saved(id));
        let own = [(SESSION_VARIABLE, ID)];
        assert_eq!(reports(ID, &own), set(ID));
        assert_eq!(reports(&ID.to_uppercase(), &own), set(&ID.to_uppercase()));
        assert_eq!(reports(OTHER, &own), SessionChange::Ignore);
        assert_eq!(reports("", &own), SessionChange::Clear);
        assert_eq!(reports(OTHER, &[(SESSION_VARIABLE, "")]), set(OTHER));
        assert_eq!(reports(OTHER, &[]), set(OTHER));
    }

    /// Checks that the hook supplies managed instructions only at the start of the run's own
    /// session and only when the command requests them (START-5).
    #[test]
    fn only_the_run_s_own_session_gets_the_instructions() {
        let output = |event: &str, session: &str, own: Option<&str>, instructions| {
            let input = json!({ "hook_event_name": event, "session_id": session }).to_string();
            let env = own.map(|own| (SESSION_VARIABLE.to_owned(), own.to_owned()));
            let hook = Hook {
                event: "session-start",
                names_cli: true,
                input: input.as_bytes(),
                env: &env.into_iter().collect(),
                folder: None,
                run_process: &|| None,
                instructions,
            };
            built_in("muse").on_hook(&hook).output
        };
        let given = output("SessionStart", ID, Some(ID), Some("hi")).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&given).unwrap(),
            json!({ "hookSpecificOutput": {
                "hookEventName": "SessionStart", "additionalContext": "hi",
            } })
        );
        assert_eq!(output("SessionStart", ID, Some(ID), None), None);
        assert_eq!(output("SessionStart", "other", Some(ID), Some("hi")), None);
        assert_eq!(output("SessionStart", ID, None, Some("hi")), None);
        assert_eq!(output("Stop", ID, Some(ID), Some("hi")), None);
    }

    /// Checks that Muse Code must start the relay directly and that a relay with no session ID in
    /// its environment cannot establish that it belongs to the run (SEC-25).
    #[test]
    fn a_relay_that_names_no_session_is_not_the_run_s() {
        let own = own_process();
        assert_eq!(
            relay_owner("muse", &[own], Some(ID), None),
            RelayOwner::Other
        );
        for session in [Some(ID), None] {
            let owner = relay_owner("muse", &[], session, None);
            assert_eq!(owner, RelayOwner::OtherSession, "{session:?}");
        }
    }

    /// Checks how Muse Code identifies a relay without a run credential (SEC-25). Before Muse Code
    /// reports the run's session, the CLI process must have the session named in the relay's
    /// environment open. Once the run has a recorded ID, that ID must be a canonical UUID and match
    /// the ID in the relay's environment. An invalid recorded ID rules out a match even if the CLI
    /// process has the relay's session open.
    ///
    /// A second instance of this test program stands in for both the CLI and the relay because macOS
    /// hides the environment variables of its own programs.
    #[test]
    fn a_relay_names_the_recorded_session_or_one_that_its_cli_has_open() {
        const RELAY: &str = "FACADE_TEST_MUSE_RELAY";
        const OPEN: &str = "016f64ad-a820-7000-8000-0123456789ab";
        if std::env::var_os(RELAY).is_some() {
            println!("\nready");
            // The test ends this process by closing its input.
            let _ = std::io::stdin().read_line(&mut String::new());
            return;
        }
        let test = format!(
            "{}::a_relay_names_the_recorded_session_or_one_that_its_cli_has_open",
            module_path!().split_once("::").unwrap().1
        );
        let home = scratch("muse-relay");
        let log = (home.join("muse/sessions/2020/01/01").join(OPEN)).join("session.jsonl");
        let (own, other) = (RelayOwner::Run, RelayOwner::OtherSession);
        for (named, cases) in [
            (
                OPEN,
                &[
                    (Some(OPEN), own),
                    (None, own),
                    (Some(ID), other),
                    (Some("ses_abc"), other),
                ][..],
            ),
            ("ses_abc", &[(Some("ses_abc"), other), (None, other)]),
        ] {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([&test, "--exact", "--nocapture"])
                .env(RELAY, "1")
                .env(SESSION_VARIABLE, named)
                .env("XDG_DATA_HOME", &*home)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
            assert!(lines.any(|line| line.is_ok_and(|line| line == "ready")));
            let process = ProcessIdentity {
                pid: child.id(),
                birth: birth(child.id()).unwrap().unwrap(),
            };
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
            let opened = json!({
                "stream": { "id": OPEN },
                "recorded_at": now.as_micros() as u64,
                "payload_type": "runtime.session.route_facts",
                "payload": { "record": { "pid": process.pid, "cwd": *home } },
            });
            write(log.clone(), &format!("{opened}\n"));
            for &(session, owner) in cases {
                let relay = NativeRelay {
                    helpers: &[],
                    cli: &process,
                    relay: &process,
                    folder: &home,
                    session,
                    meta: None,
                };
                let found = built_in("muse").relay_owner(&relay);
                assert_eq!(found, Ok(owner), "{named}, recorded {session:?}");
            }
            drop(child.stdin.take());
            child.wait().unwrap();
        }
    }

    /// Checks that the parser can read each form of hook command that earlier versions wrote
    /// (START-29).
    #[test]
    fn an_encoded_hook_command_reads_as_its_words() {
        let script = "$env:FACADE_HOME='C:\\it''s'; & 'C:\\facade.exe' 'hook' 'approve' 'muse'; exit $LASTEXITCODE";
        assert_eq!(
            hook_command_words(&encoded_powershell(script)).unwrap(),
            [
                "FACADE_HOME=C:\\it's",
                "C:\\facade.exe",
                "hook",
                "approve",
                "muse"
            ]
        );
        for other in [
            "& 'facade' 'hook'",
            "& 'facade'; 'hook'; exit $LASTEXITCODE",
        ] {
            assert_eq!(
                powershell_words(&encoded_powershell(other)),
                None,
                "{other}"
            );
        }
    }
}
