//! Builds MCP server entries and the commands that launch the relay.

use std::fmt;
use std::path::Path;

use facade_base::programs::program_name;
use facade_base::system::{SYSTEM, System};
use serde_json::{Value, json};

use crate::interface::config::{encoded_powershell, powershell_word};

/// The name of Facade Framework's MCP server in each CLI's configuration.
pub const SERVER: &str = "facade";

/// The program of Facade Framework's server. A `facade` server that runs it is Facade Framework's
/// own, a guest's or another Facade home's; any other `facade` server is the person's own.
const SERVER_PROGRAM: &str = "facade-mcp";

/// The conventional JSON project server file.
pub const MCP_FILE: &str = ".mcp.json";

/// The launcher reads the credential from this variable when several runs use the same entry.
pub const RUN_TOKEN: &str = "FACADE_RUN_TOKEN";

/// The argument that precedes the credential for a managed run's MCP relay.
pub const RUN_CREDENTIAL_ARG: &str = "--run-credential";

/// How long a CLI gives one of Facade Framework's tool calls, in seconds: more than any call takes,
/// with its response's way back.
pub const CALL_SECONDS: u64 = 3660;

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
    /// The program to start.
    pub program: &'a str,
    /// The arguments to pass to the program.
    pub args: Vec<String>,
    /// The environment variables to set, as name and value pairs.
    pub env: Vec<(&'a str, &'a str)>,
}

/// An entry with an explicit stdio transport.
pub fn stdio_entry(entry: &ServerEntry) -> Value {
    json!({
        "type": "stdio", "command": entry.program, "args": entry.args, "env": env_object(entry),
    })
}

/// The entry's variables as a JSON object.
pub fn env_object(entry: &ServerEntry) -> Value {
    entry.env.iter().copied().collect()
}

/// The command and arguments, on this system, of a launcher of `program`, the relay, for a server
/// entry that holds no run's identity: it takes the run's credential from [`RUN_TOKEN`] in the
/// CLI's environment, takes it out of the relay's, and gives it to the relay. The launcher starts
/// the relay only if the credential has the expected format. A session gets no tools if the person
/// starts it without a credential or the CLI passes a literal `${…}` reference.
pub(crate) fn launcher(program: &str) -> (String, Vec<String>) {
    if SYSTEM == System::Windows {
        return windows_launcher(program);
    }
    // Keep the token out of brace expansions that the CLI could replace before the shell runs.
    let check = concat!(
        "case $token in *[!0-9a-f]*) exit 1;; ",
        "????????????????????????????????????????????????????????????????) ;; ",
        "*) exit 1;; esac"
    );
    let script = format!(
        r#"token=${RUN_TOKEN}
unset {RUN_TOKEN}
{check}
if [ -n "$token" ]; then exec "$1" {RUN_CREDENTIAL_ARG} "$token"; fi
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

/// Builds a command to launch the relay with inherited handles so MCP traffic bypasses PowerShell.
fn windows_launcher(program: &str) -> (String, Vec<String>) {
    let program = powershell_word(program);
    let script = format!(
        r#"$ErrorActionPreference = 'Stop'
$token = $env:{RUN_TOKEN}
if (-not $token) {{ exit 1 }}
$start = [System.Diagnostics.ProcessStartInfo]::new()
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The script that encoded PowerShell's last argument holds.
    fn script_of(args: &[String]) -> String {
        let bytes = facade_base::base64::decode(args.last().unwrap()).unwrap();
        let (pairs, rest) = bytes.as_chunks::<2>();
        assert!(rest.is_empty(), "encoded PowerShell is UTF-16");
        let units: Vec<u16> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        String::from_utf16(&units).unwrap()
    }

    /// The launcher requires a credential in the expected format. It starts no relay if the
    /// credential is missing or the CLI passes a literal `${…}` reference.
    #[test]
    fn the_launcher_starts_no_relay_without_the_run_s_credential() {
        if SYSTEM != System::Unix {
            return;
        }
        let token = "0123456789abcdef".repeat(4);
        let run = |given: Option<&str>| {
            let (program, args) = launcher("/bin/echo");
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
            run(Some(&token)),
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
            assert!(!run(given).0, "{given:?}");
        }
        // A CLI that replaces `${…}` in a server's arguments leaves the script whole.
        let (_, args) = launcher("/bin/echo");
        assert!(args.iter().all(|arg| !arg.contains("${")), "{args:?}");
    }

    /// On Windows, the launcher runs an encoded PowerShell script. It reads `FACADE_RUN_TOKEN` and
    /// starts the relay only if the credential has the expected format. It passes the credential as
    /// `--run-credential` and removes it from the relay's environment.
    #[test]
    fn the_windows_launcher_passes_the_run_s_credential_from_the_environment() {
        let program = r"C:\Facade\bin\facade-mcp.exe";
        let (command, args) = windows_launcher(program);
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
    }
}
