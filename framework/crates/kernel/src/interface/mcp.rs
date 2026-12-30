//! Provides the values each driver needs to write Facade Framework's MCP server entry for a run.
//! Also builds the command that launches the relay from an entry shared by several runs.

use std::fmt;

use facade_base::system::{SYSTEM, System};

/// The name of Facade Framework's MCP server in each CLI's configuration.
pub const SERVER: &str = "facade";

/// The launcher reads the credential from this variable when several runs use the same entry.
pub const RUN_TOKEN: &str = "FACADE_RUN_TOKEN";

/// The argument that precedes the credential for a managed run's MCP relay.
pub const RUN_CREDENTIAL_ARG: &str = "--run-credential";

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

/// Builds the command and arguments for starting the relay `program` from a shared server entry.
/// The CLI must pass [`RUN_TOKEN`] to the servers it starts. On Unix, the shell command reads the
/// credential from that variable, unsets it and starts the relay only if the credential consists of
/// 64 lowercase hexadecimal digits. It passes the credential as an argument. On Windows, the relay
/// starts directly, reads and removes the variable and checks the same format itself. Without a run
/// credential, sessions started outside Facade Framework cannot use its tools (SEC-21, SEC-43).
///
/// This function only builds the command. It does not check or run `program`, whose path may come
/// from a file written by someone else. Drivers match the command exactly to recognize entries
/// written by 0.1.0 and 0.1.1. Changing even one character would break that match.
pub fn launcher(program: &str) -> (String, Vec<String>) {
    if SYSTEM == System::Windows {
        // The relay itself checks the credential.
        return (program.into(), vec!["--run-credential-from-env".into()]);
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
        vec!["-c".into(), script, "facade-mcp".into(), program.into()],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
