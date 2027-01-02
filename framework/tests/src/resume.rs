//! Helpers for running session hooks, checking the recorded session and resuming an agent.

use std::io::Write;
use std::path::Path;
use std::process::{Output, Stdio};

use facade_kernel::interface::session::{Reported, write_session_file};
use serde_json::{Value, json};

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

/// Runs `facade hook <args>` as a CLI would, with `env` set and `input` on standard input.
pub fn hook(
    home: &TestHome,
    args: &[&str],
    env: &[(&str, &str)],
    input: impl AsRef<[u8]>,
) -> Output {
    let mut child = home
        .command(&test_binaries().facade)
        .arg("hook")
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The hook may exit without finding a run, after reading one byte over the 1 MiB limit or after
    // waiting one second for input. The pipe may close before the test finishes writing.
    let _ = child.stdin.take().unwrap().write_all(input.as_ref());
    child.wait_with_output().unwrap()
}

/// Runs the `session-start` command used by 0.1.0 and 0.1.1. Its only argument is `file`, the path
/// to the run's session file.
pub fn run_hook(home: &TestHome, file: &Path, input: &[u8], env: &[(&str, &str)]) -> Output {
    hook(home, &["session-start", file.to_str().unwrap()], env, input)
}

/// Native input to the SessionStart hook of an Antigravity plugin.
pub fn antigravity_start(id: &str, root: &str) -> Value {
    json!({
        "hookEventName": "SessionStart", "conversationId": id, "rootConversationId": root,
    })
}

/// Reports `session` for the current run of `agent`, with the transcript path `saved_in` if
/// supplied. The plugin for OpenCode and the extensions for Pi and Oh My Pi write the session file
/// directly. Other CLIs use a hook. Grok Build accepts reports only from descendants of its own
/// process, so this helper cannot report a session for it.
pub fn report_session(home: &TestHome, agent: &str, session: &str, saved_in: Option<&Path>) {
    let path = session_file(home, agent);
    let (file, run) = (path.to_str().unwrap(), path.parent().unwrap());
    let record = home.agent_record(agent).unwrap();
    let cli = record["cli"].as_str().unwrap();
    let started = json!({
        "hook_event_name": "SessionStart", "session_id": session, "transcript_path": saved_in,
    });
    let (args, env, input) = match cli {
        "opencode" | "pi" | "omp" => {
            let reported = Reported {
                id: session.into(),
                saved_in: saved_in.map(Path::to_path_buf),
            };
            return write_session_file(&path, Some(&reported)).unwrap();
        }
        "agy" => (
            vec!["session-start", file],
            vec![],
            antigravity_start(session, session),
        ),
        "kiro-cli" => {
            let run = run.to_str().unwrap();
            let env = vec![("FACADE_AGENT", agent), ("FACADE_RUN", run)];
            (vec!["session-start"], env, started)
        }
        _ => (vec!["session-start", file], vec![], started),
    };
    let named = ["--cli", cli, "--home", home.path.to_str().unwrap()];
    let output = hook(home, &[&args[..], &named].concat(), &env, input.to_string());
    assert!(output.status.success(), "{}", stderr(&output));
}
