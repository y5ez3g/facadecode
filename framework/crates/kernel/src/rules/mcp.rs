//! Defines rules for each CLI's MCP client and builds server entries and launcher commands.
//!
//! When a relay presents no run credential, the daemon supplies process information. This module
//! checks the host and session evidence to help the daemon match the relay to a managed run
//! (SEC-25).

use std::fmt::{self, Display};
use std::path::{Path, PathBuf};

use facade_base::programs::program_name;
use facade_base::system::{SYSTEM, System, env_var};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::rules::catalog::{Catalog, Cli, Env, given, is_uuid};
use crate::rules::config::{encoded_powershell, powershell_word};
use crate::rules::environment::{EnvironmentRule, Role};
use crate::rules::rule_text::Wrong;
use crate::rules::session::canonical_id;

/// The name of Facade Framework's MCP server in each CLI's configuration.
pub const SERVER: &str = "facade";

/// The program of Facade Framework's server. A `facade` server that runs it is Facade Framework's
/// own, a guest's or another Facade home's; any other `facade` server is the person's own.
const SERVER_PROGRAM: &str = "facade-mcp";

/// The conventional JSON project server file.
pub const MCP_FILE: &str = ".mcp.json";

/// The file of a run's own server configuration.
pub const MCP_CONFIG: &str = "mcp.json";

/// The launcher reads the credential from this variable when several runs use the same entry.
pub const RUN_TOKEN: &str = "FACADE_RUN_TOKEN";

/// The argument that precedes the credential for a managed run's MCP relay.
pub const RUN_CREDENTIAL_ARG: &str = "--run-credential";

/// How long a CLI gives one of Facade Framework's tool calls, in seconds: more than any call takes,
/// with its response's way back.
pub const CALL_SECONDS: u64 = 3660;

/// What every refusal of a server of the person's own ends with.
pub const LEFT_AS_IT_IS: &str =
    "The configuration was left unchanged. Facade Framework tools are unavailable for this run";

/// What the CLI's MCP client does.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpRule {
    /// The processes from the managed CLI to the relay's parent, in order. An empty list means
    /// that the CLI starts the relay itself.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "Vec<NativeRelayHost>")]
    pub native_relay_chain: Option<Vec<NativeRelayHost>>,
    /// Whether the CLI starts the relay at startup and lists its tools only on the first turn.
    #[serde(default)]
    pub(crate) deferred_tool_list: bool,
    /// The `_meta` key in which a tool call names its session.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) session_meta_key: Option<String>,
    /// Whether the CLI gets the managed instructions through its own channel.
    #[serde(default)]
    pub(crate) managed_instructions_from_hook: bool,
    /// Where a tool call or its relay names the session.
    #[serde(default)]
    pub(crate) evidence: Evidence,
    /// What a person types in the CLI to reload its MCP servers.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) reconnect_command: Option<String>,
    /// What the CLI writes where it cuts a long argument short.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "given"
    )]
    #[schemars(with = "String")]
    pub(crate) truncation_mark: Option<String>,
}

impl McpRule {
    pub(crate) fn check(&self) -> Result<(), Wrong> {
        let from_metadata = matches!(
            self.evidence,
            Evidence::MetadataUuid | Evidence::MetadataSession
        );
        if from_metadata && self.session_meta_key.is_none() {
            return Err(Wrong::value(
                "mcp.evidence",
                "this value of mcp.evidence requires mcp.session_meta_key",
            ));
        }
        Ok(())
    }

    /// Checks that `launch.env` assigns the `relay_session` role to a variable when
    /// `mcp.evidence` is `environment_uuid`.
    pub(crate) fn check_evidence(&self, variables: &EnvironmentRule) -> Result<(), Wrong> {
        let relay_session = variables.with_role(Role::RelaySession).next();
        if self.evidence == Evidence::EnvironmentUuid && relay_session.is_none() {
            return Err(Wrong::value(
                "mcp.evidence",
                "mcp.evidence is environment_uuid but no variable in launch.env has the \
                 relay_session role",
            ));
        }
        Ok(())
    }
}

/// A process between the managed CLI and the relay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NativeRelayHost {
    /// The helper runs the same executable as the managed process.
    ManagedExecutable,
    /// The helper runs this executable name, as read from its loaded image.
    Executable(String),
}

/// Where a tool call or its relay names the session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    /// Nowhere.
    #[default]
    None,
    /// A UUID in the relay's environment, in the variable with the `relay_session` role.
    EnvironmentUuid,
    /// A UUID in the call's metadata, under `session_meta_key`.
    MetadataUuid,
    /// A session ID that is no UUID, in the call's metadata, under `session_meta_key`.
    MetadataSession,
}

/// What the CLIs write where they cut a long argument short. A message that holds one was cut
/// before Facade Framework got it.
pub fn truncation_marks(catalog: &Catalog) -> impl Iterator<Item = &str> {
    (catalog.clis().iter()).filter_map(|cli| cli.profile().mcp.truncation_mark.as_deref())
}

/// Whether the CLI gets the managed instructions through its own channel, so that the MCP server
/// leaves them out.
pub fn instructs_by_hook(cli: &Cli) -> bool {
    cli.profile().mcp.managed_instructions_from_hook
}

/// Whether the CLI starts the relay at startup and lists its tools only on the first turn.
pub fn defers_tool_list(cli: &Cli) -> bool {
    cli.profile().mcp.deferred_tool_list
}

/// What a person types in the CLI to reload its MCP servers. None where the CLI is not known, or
/// has no such command.
pub fn reconnect_hint(cli: Option<&Cli>) -> Option<&str> {
    cli?.profile().mcp.reconnect_command.as_deref()
}

/// Facade Framework's MCP server for one run: the relay that the run's CLI starts.
#[derive(Clone, Copy)]
pub struct Relay<'a> {
    /// The `facade-mcp` program.
    pub program: &'a str,
    /// The credential by which the daemon knows the run.
    pub credential: &'a str,
    /// The run's agent, its `FACADE_AGENT`.
    pub agent: &'a str,
    /// The Facade home, its `FACADE_HOME`.
    pub home: &'a str,
    /// What the model is told of Facade Framework's tools, for a CLI that shows its model no
    /// server's instructions.
    pub instructions: &'a str,
}

impl<'a> Relay<'a> {
    /// The relay's entry in a configuration that only this run reads. The credential names the
    /// run, so the entry's variables hold only the Facade home.
    pub fn entry(&self) -> ServerEntry<'a> {
        ServerEntry {
            program: self.program,
            args: vec![RUN_CREDENTIAL_ARG.into(), self.credential.into()],
            env: vec![("FACADE_HOME", self.home)],
        }
    }

    /// The variables a hook of the run's gets with the server, for a CLI that runs hooks without
    /// its own environment.
    pub fn hook_variables(&self) -> impl Iterator<Item = (&'a str, &'a str)> + use<'a> {
        [("FACADE_AGENT", self.agent)].into_iter()
    }
}

impl fmt::Debug for Relay<'_> {
    /// Leaves out the run's credential.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Relay")
            .field("program", &self.program)
            .field("agent", &self.agent)
            .field("home", &self.home)
            .finish_non_exhaustive()
    }
}

/// A server's entry in a CLI's configuration, before it takes the CLI's own form: the relay, or a
/// launcher of it.
#[derive(Clone)]
pub struct ServerEntry<'a> {
    pub program: &'a str,
    pub args: Vec<String>,
    pub env: Vec<(&'a str, &'a str)>,
}

/// An entry with an explicit stdio transport.
pub fn stdio_entry(entry: &ServerEntry) -> Value {
    json!({
        "type": "stdio", "command": entry.program, "args": entry.args, "env": env_object(entry),
    })
}

/// A command without a transport tag.
pub fn command_entry(entry: &ServerEntry) -> Value {
    json!({ "command": entry.program, "args": entry.args, "env": env_object(entry) })
}

/// The entry's variables as a JSON object.
pub fn env_object(entry: &ServerEntry) -> Value {
    entry.env.iter().copied().collect()
}

/// The file that gives a CLI the one server `entry`, and its text.
pub fn mcp_config(entry: Value) -> (String, String) {
    let config = json!({ "mcpServers": { SERVER: entry } });
    (MCP_CONFIG.into(), format!("{config:#}\n"))
}

/// The command and arguments, on this system, of a launcher of `program`, the relay, for a server
/// entry that holds no run's identity: it takes the run's credential from [`RUN_TOKEN`] in the
/// CLI's environment, takes it out of the relay's, and gives it to the relay. Where `required`,
/// a launcher without a credential of the run's form, as in a session the person starts or from a
/// CLI that passes a `${…}` reference on as it is, starts no relay, so that session gets no tools.
pub fn launcher(program: &str, required: bool) -> (String, Vec<String>) {
    if SYSTEM == System::Windows {
        return windows_launcher(program, required);
    }
    // Keep the token out of brace expansions that the CLI could replace before the shell runs.
    let check = if required {
        concat!(
            "case $token in *[!0-9a-f]*) exit 1;; ",
            "????????????????????????????????????????????????????????????????) ;; ",
            "*) exit 1;; esac\n"
        )
    } else {
        ""
    };
    let script = format!(
        r#"token=${RUN_TOKEN}
unset {RUN_TOKEN}
{check}if [ -n "$token" ]; then exec "$1" {RUN_CREDENTIAL_ARG} "$token"; fi
exec "$1""#,
    );
    (
        "/bin/sh".into(),
        vec!["-c".into(), script, SERVER_PROGRAM.into(), program.into()],
    )
}

/// Whether an entry runs the relay, with a command string or a command array.
pub fn runs_facade_mcp(entry: &Value) -> bool {
    let program = match &entry["command"] {
        Value::Array(words) => words.first().and_then(Value::as_str),
        command => command.as_str(),
    };
    is_server_program(program)
}

/// Whether `program` is a path of `facade-mcp`, by its name as this system runs it:
/// `facade-mcp.exe` on Windows.
pub fn is_server_program(program: Option<&str>) -> bool {
    program.is_some_and(|program| program_name(Path::new(program)) == SERVER_PROGRAM)
}

/// The `facade` server among `servers` of the configuration in `file`, if it names one.
pub fn facade_in(file: &Path, servers: &Value) -> Option<(String, Value)> {
    Some((file.display().to_string(), servers.get(SERVER)?.clone()))
}

/// Why the `facade` server that `place` defines stays, and the run gets no tools.
pub fn foreign_server(place: impl Display) -> String {
    format!(
        "{place} defines a {SERVER} server that does not belong to Facade Framework. {LEFT_AS_IT_IS}"
    )
}

/// The processes from the managed CLI to its relay's parent. An empty chain means that the managed
/// process starts the relay itself; None, that a relay without a credential is never the run's.
pub fn native_chain(cli: &Cli) -> Option<&[NativeRelayHost]> {
    cli.profile().mcp.native_relay_chain.as_deref()
}

/// Whether a process between the managed CLI and its relay, running the executable `observed`, is
/// the `expected` one. `managed` reads the managed process's executable.
pub fn native_host_matches(
    expected: &NativeRelayHost,
    observed: Option<&Path>,
    managed: impl FnOnce() -> Option<PathBuf>,
) -> bool {
    let Some(image) = observed else {
        return false;
    };
    match expected {
        NativeRelayHost::ManagedExecutable => managed().as_deref() == Some(image),
        NativeRelayHost::Executable(name) => program_name(image) == *name,
    }
}

/// Whether the relay's native session is the run's. `relay_env` reads the relay's environment,
/// which only a CLI that names its session there needs. `evidence` compares the run's `recorded`
/// session with the call's. Before the run has reported one, `live` checks the session the relay
/// names against the running CLI.
pub fn native_session_matches<E>(
    cli: &Cli,
    recorded: Option<&str>,
    relay_env: impl FnOnce() -> Option<Env>,
    evidence: impl FnOnce(&str, &Env) -> bool,
    live: impl FnOnce(&str) -> Result<bool, E>,
) -> Result<bool, E> {
    if !names_session(cli) {
        return Ok(true);
    }
    let variable = session_variable(cli);
    let env = if variable.is_some() {
        let Some(env) = relay_env() else {
            return Ok(false);
        };
        env
    } else {
        Env::new()
    };
    if let Some(session) = recorded {
        return Ok(evidence(session, &env));
    }
    let Some(id) = variable.and_then(|name| env_var(&env, name)) else {
        return Ok(false);
    };
    live(id)
}

/// Whether this call carries the canonical session ID of the run where its CLI names it. The
/// caller verifies the relay's connection to the run before using this evidence.
pub fn session_evidence(cli: &Cli, recorded: &str, relay_env: &Env, meta: Option<&Value>) -> bool {
    if canonical_id(cli, recorded).as_deref() != Some(recorded) {
        return false;
    }
    let mcp = &cli.profile().mcp;
    let metadata = || meta?.get(mcp.session_meta_key.as_deref()?)?.as_str();
    let reported = match mcp.evidence {
        Evidence::EnvironmentUuid if is_uuid(recorded) => {
            session_variable(cli).and_then(|name| env_var(relay_env, name))
        }
        Evidence::MetadataUuid if is_uuid(recorded) => metadata(),
        Evidence::MetadataSession => metadata(),
        _ => None,
    };
    reported == Some(recorded)
}

/// Builds a command to launch the relay with inherited handles so MCP traffic bypasses PowerShell.
fn windows_launcher(program: &str, required: bool) -> (String, Vec<String>) {
    let program = powershell_word(program);
    let required = if required {
        "if (-not $token) { exit 1 }\n"
    } else {
        ""
    };
    let script = format!(
        r#"$ErrorActionPreference = 'Stop'
$token = $env:{RUN_TOKEN}
{required}$start = [System.Diagnostics.ProcessStartInfo]::new()
$start.FileName = {program}
$start.UseShellExecute = $false
$start.EnvironmentVariables.Remove('{RUN_TOKEN}')
if ($token) {{
    if ($token -cnotmatch '^[0-9a-f]{{64}}$') {{ exit 1 }}
    $start.Arguments = "{RUN_CREDENTIAL_ARG} $token"
}}
$child = [System.Diagnostics.Process]::Start($start)
$child.WaitForExit()
exit $child.ExitCode
"#,
    );
    let command = encoded_powershell(&script);
    let mut words = command.split_ascii_whitespace().map(str::to_owned);
    let launcher = words.next().expect("encoded PowerShell names its program");
    (launcher, words.collect())
}

/// Whether a call or its relay has to name the run's session.
fn names_session(cli: &Cli) -> bool {
    session_variable(cli).is_some() || cli.profile().mcp.session_meta_key.is_some()
}

/// The variable in which a relay's environment names its session. Only a CLI that has one needs
/// that environment read, and only its relay can be checked before the run reports a session.
fn session_variable(cli: &Cli) -> Option<&str> {
    cli.profile().variables().name_of(Role::RelaySession)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::catalog::tests::catalog;

    #[test]
    fn truncation_marks_come_from_every_cli_that_has_one() {
        let marked = json!({ "catalog": { "order": 2 }, "mcp": { "truncation_mark": "[cut]" } });
        let catalog = catalog(&[("one", json!({})), ("two", marked)]);
        assert_eq!(truncation_marks(&catalog).collect::<Vec<_>>(), ["[cut]"]);
    }

    /// The script that encoded PowerShell's last argument holds.
    fn script_of(args: &[String]) -> String {
        let bytes = facade_base::base64::decode(args.last().unwrap()).unwrap();
        let (pairs, rest) = bytes.as_chunks::<2>();
        assert!(rest.is_empty(), "encoded PowerShell is UTF-16");
        let units: Vec<u16> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        String::from_utf16(&units).unwrap()
    }

    /// A launcher that requires the run's credential starts the relay only with one of its form:
    /// not without one, and not with a `${…}` reference a CLI passed on as it is. One that does not
    /// require it starts the relay without one too.
    #[test]
    fn a_required_launcher_starts_no_relay_without_the_run_s_credential() {
        if SYSTEM != System::Unix {
            return;
        }
        let token = "0123456789abcdef".repeat(4);
        let run = |required: bool, given: Option<&str>| {
            let (program, args) = launcher("/bin/echo", required);
            let mut command = std::process::Command::new(program);
            command.args(args).env_remove(RUN_TOKEN);
            if let Some(given) = given {
                command.env(RUN_TOKEN, given);
            }
            let output = command.output().unwrap();
            (
                output.status.success(),
                String::from_utf8_lossy(&output.stdout).trim().to_string(),
            )
        };
        assert_eq!(
            run(true, Some(&token)),
            (true, format!("{RUN_CREDENTIAL_ARG} {token}"))
        );
        for given in [
            None,
            Some(""),
            Some("${FACADE_RUN_TOKEN}"),
            Some("abc"),
            Some(&token[1..]),
            Some(&format!("{token}0")),
            Some(&token.to_uppercase()),
        ] {
            assert!(!run(true, given).0, "{given:?}");
        }
        assert_eq!(run(false, None), (true, String::new()));
        // A CLI that replaces `${…}` in a server's arguments leaves the script whole.
        let (_, args) = launcher("/bin/echo", true);
        assert!(args.iter().all(|arg| !arg.contains("${")), "{args:?}");
    }

    /// On Windows the launcher is encoded PowerShell. It takes the run's credential from
    /// FACADE_RUN_TOKEN, starts nothing without one where one is required, keeps it out of the
    /// relay's environment, and passes it to the relay as `--run-credential`.
    #[test]
    fn the_windows_launcher_passes_the_run_s_credential_from_the_environment() {
        let program = r"C:\Facade\bin\facade-mcp.exe";
        let (command, args) = windows_launcher(program, true);
        assert_eq!(command, "powershell.exe");
        let script = script_of(&args);
        for line in [
            "$token = $env:FACADE_RUN_TOKEN".to_string(),
            "if (-not $token) { exit 1 }".into(),
            format!("$start.FileName = '{program}'"),
            "$start.EnvironmentVariables.Remove('FACADE_RUN_TOKEN')".into(),
            "if ($token -cnotmatch '^[0-9a-f]{64}$') { exit 1 }".into(),
            "$start.Arguments = \"--run-credential $token\"".into(),
        ] {
            assert!(script.contains(&line), "{line}\n{script}");
        }
        let (_, args) = windows_launcher(program, false);
        let optional = script_of(&args);
        assert!(!optional.contains("if (-not $token)"), "{optional}");
        assert!(optional.contains("--run-credential $token"), "{optional}");
    }

    #[test]
    fn a_host_runs_the_managed_executable_or_the_named_one() {
        let managed = || Some(PathBuf::from("/opt/tool"));
        let same = NativeRelayHost::ManagedExecutable;
        assert!(native_host_matches(
            &same,
            Some(Path::new("/opt/tool")),
            managed
        ));
        assert!(!native_host_matches(
            &same,
            Some(Path::new("/opt/other")),
            managed
        ));
        assert!(!native_host_matches(
            &same,
            Some(Path::new("/opt/tool")),
            || None
        ));
        assert!(!native_host_matches(&same, None, || None));
        let named = NativeRelayHost::Executable("helper".into());
        assert!(native_host_matches(
            &named,
            Some(Path::new("/opt/helper")),
            || None
        ));
        assert!(!native_host_matches(
            &named,
            Some(Path::new("/opt/tool")),
            managed
        ));
    }

    /// SEC-25: a relay is the run's only by the session source its CLI declares, and the running
    /// CLI is asked only before the run has reported a session.
    #[test]
    fn a_native_session_is_checked_where_the_cli_declares_it() {
        let catalog = catalog(&[
            ("none", json!({})),
            (
                "env",
                json!({ "catalog": { "order": 2 },
                    "launch": { "env": { "variables": [
                        { "name": "TOOL_SESSION", "roles": ["session", "relay_session"] }] } },
                    "mcp": { "evidence": "environment_uuid" } }),
            ),
            (
                "meta",
                json!({ "catalog": { "order": 3 }, "mcp": {
                    "evidence": "metadata_uuid", "session_meta_key": "session" } }),
            ),
        ]);
        let check = |cli: &str, recorded, env: Option<&str>| {
            native_session_matches(
                catalog.get(cli).unwrap().unwrap(),
                recorded,
                || Some(Env::from([("TOOL_SESSION".to_owned(), env?.to_owned())])),
                |session, env| env.get("TOOL_SESSION").is_none_or(|given| given == session),
                |id| {
                    if id == "live" {
                        Ok(true)
                    } else {
                        Err(id.to_owned())
                    }
                },
            )
        };
        assert_eq!(check("none", None, None), Ok(true));
        assert_eq!(check("env", Some("one"), None), Ok(false), "unread");
        assert_eq!(check("env", Some("one"), Some("one")), Ok(true));
        assert_eq!(check("env", Some("one"), Some("two")), Ok(false));
        assert_eq!(check("env", None, Some("live")), Ok(true));
        assert_eq!(check("env", None, Some("gone")), Err("gone".into()));
        assert_eq!(check("meta", Some("one"), None), Ok(true));
        assert_eq!(check("meta", None, None), Ok(false));
    }

    /// SEC-25: an empty chain is a relay the CLI starts itself, and no chain is no relay.
    #[test]
    fn a_call_is_the_run_s_only_where_its_cli_names_the_same_session() {
        const ID: &str = "86da4482-2bae-4a45-b193-a5664c19826a";
        let catalog = catalog(&[
            ("none", json!({})),
            (
                "meta",
                json!({ "catalog": { "order": 2 }, "mcp": {
                    "native_relay_chain": [], "evidence": "metadata_uuid",
                    "session_meta_key": "thread" } }),
            ),
            (
                "env",
                json!({ "catalog": { "order": 3 },
                    "launch": { "env": { "variables": [
                        { "name": "TOOL_SESSION", "roles": ["session", "relay_session"] }] } },
                    "mcp": { "evidence": "environment_uuid" } }),
            ),
        ]);
        let cli = |name: &str| catalog.get(name).unwrap().unwrap();
        assert_eq!(native_chain(cli("none")), None);
        assert_eq!(native_chain(cli("meta")), Some(&[][..]));
        assert_eq!(session_variable(cli("env")), Some("TOOL_SESSION"));
        assert_eq!(
            ["none", "meta", "env"].map(|name| names_session(cli(name))),
            [false, true, true]
        );
        let env = |id: &str| Env::from([("TOOL_SESSION".to_owned(), id.to_owned())]);
        let meta = |id: &str| json!({ "thread": id });
        for (name, env, meta, same) in [
            ("none", env(ID), Some(meta(ID)), false),
            ("meta", Env::new(), Some(meta(ID)), true),
            ("meta", Env::new(), Some(meta("other")), false),
            ("meta", env(ID), None, false),
            ("env", env(ID), None, true),
            ("env", env("other"), Some(meta(ID)), false),
        ] {
            assert_eq!(
                session_evidence(cli(name), ID, &env, meta.as_ref()),
                same,
                "{name}"
            );
        }
        let upper = ID.to_uppercase();
        assert!(!session_evidence(cli("env"), &upper, &env(&upper), None));
    }
}
