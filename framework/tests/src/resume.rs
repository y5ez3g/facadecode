//! Helpers for running session hooks, checking the recorded session and resuming an agent.

use std::io::Write;
use std::process::{Output, Stdio};

use serde_json::Value;

use crate::*;

pub const FIRST: &str = "86da4482-2bae-4a45-b193-a5664c19826a";

pub const SECOND: &str = "96da4482-2bae-4a45-b193-a5664c19826b";

pub fn inspected_agent(home: &TestHome, agent: &str) -> Value {
    home.inspect_agent(agent)["agent"].clone()
}

/// Runs `facade resume -d <agent>` without a terminal, with the test programs on `PATH` so the fake
/// CLI's rule finds its program.
pub fn resume(home: &TestHome, agent: &str) -> Output {
    home.command(&test_binaries().facade)
        .env("PATH", home.path_with_test_programs())
        .args(["resume", "-d", agent])
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// Waits until the agent's record shows `session`.
pub fn records_session(home: &TestHome, name: &str, session: Option<&str>) -> bool {
    wait_until(secs(10), || {
        home.agent_from_watch(name)
            .is_some_and(|agent| agent.get("session").and_then(Value::as_str) == session)
    })
}

/// The session file of the agent's current run.
pub fn session_file(home: &TestHome, agent: &str) -> std::path::PathBuf {
    let runs: Vec<_> = std::fs::read_dir(home.path.join("framework/runs").join(agent))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(runs.len(), 1, "one run folder per agent: {runs:?}");
    runs[0].join("session")
}

/// Makes the test CLI write a line every half second. If the test runs a hook that writes late, the
/// extra output prompts the daemon to check the session file again.
pub const KEEPS_WRITING: (&str, &str) = ("FAKECLI_PRINT_MS", "500");

/// Runs `facade hook session-start` as a CLI's hook would, with `input` on standard input.
pub fn run_hook(
    home: &TestHome,
    file: &std::path::Path,
    input: &[u8],
    env: &[(&str, &str)],
) -> Output {
    let mut command = home.command(&test_binaries().facade);
    command
        .args(["hook", "session-start"])
        .arg(file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (name, value) in env {
        command.env(name, value);
    }
    let mut child = command.spawn().unwrap();
    // The hook stops reading after 1 MiB and a byte, or after a second: the rest of a longer input
    // can meet a closed pipe.
    let _ = child.stdin.take().unwrap().write_all(input);
    child.wait_with_output().unwrap()
}
