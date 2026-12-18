//! MSG-29, MSG-31, MSG-33, MSG-39. A send never types a space or a Backspace
//! to decide whether the terminal holds a hint. Check the actual keys read by
//! a test CLI that shows both hints and old text in the same color.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use facade_scenarios::serde_json::json;

use facade_scenarios::*;

const SESSION: &str = "5a7c1e42-9d3b-4f60-8a21-0c4b7d9e6f13";
const DRAFT: &str = "hello there";
const SEND_TIMEOUT: u64 = 9;

/// The file the test CLI of agent `name` writes the bytes it reads to.
fn keys_file(home: &TestHome, name: &str) -> PathBuf {
    home.project.parent().unwrap().join(format!("{name}.keys"))
}

/// The keys the test CLI read outside bracketed pastes: what Facade Framework pressed and the person typed,
/// without the messages it pasted.
fn pressed(file: &Path) -> Vec<u8> {
    let bytes = std::fs::read(file).unwrap_or_default();
    let (mut out, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        if bytes[at..].starts_with(b"\x1b[200~") {
            at = bytes[at..]
                .windows(6)
                .position(|end| end == b"\x1b[201~")
                .map_or(bytes.len(), |end| at + end + 6);
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    out
}

fn expect_keys(file: &Path, expected: &[u8], context: &str) {
    // The delivery receipt can arrive before the test CLI records a key it was sent.
    assert!(
        wait_until(secs(30), || pressed(file).len() >= expected.len()),
        "{context}: the test CLI recorded {:?}",
        pressed(file)
    );
    assert_eq!(pressed(file), expected, "{context}");
}

/// Starts the test CLI as Muse, agent `name`, with `env`, its keys going to its file, and waits
/// until it shows `shown` after its prompt. Returns the agent's ID.
fn start(home: &TestHome, name: &str, env: &[(&str, &str)], shown: &str) -> String {
    let entry = json!({ "type": "muse", "command": test_binaries().fakecli });
    std::fs::create_dir_all(&home.path).unwrap();
    std::fs::write(
        home.path.join("facade.json"),
        json!({ "clis": { "fake muse": entry } }).to_string(),
    )
    .unwrap();
    let started = home
        .command(&test_binaries().facade)
        .env("PATH", home.path_with_test_programs())
        .env("FAKECLI_KEYS", keys_file(home, name))
        .env("FAKECLI_LOOK", "muse")
        .envs(env.iter().copied())
        .args(["start", "-d", "--name", name, "fake muse"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    let id = started_id(&stdout(&started));
    assert!(
        wait_for_screen_text(home, name, &format!("❯ {shown}")),
        "{}",
        home.screen(name)
    );
    id
}

/// Reports `SESSION` as the session of the run of agent `agent`, named `name`, as Muse's
/// session-start hook does.
fn report_session(home: &TestHome, agent: &str, name: &str) {
    let runs: Vec<_> = std::fs::read_dir(home.path.join("framework/runs").join(agent))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(runs.len(), 1, "{runs:?}");
    let mut hook = home
        .command(&test_binaries().facade)
        .args(["hook", "session-start"])
        .arg(runs[0].join("session"))
        .env("MUSE_SESSION_ID", SESSION)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let input = format!(r#"{{"hook_event_name":"SessionStart","session_id":"{SESSION}"}}"#);
    let _ = hook.stdin.take().unwrap().write_all(input.as_bytes());
    assert!(hook.wait().unwrap().success());
    assert!(
        wait_until(secs(10), || home
            .agent_from_watch(name)
            .is_some_and(|listed| listed["session"] == SESSION)),
        "the run's session is recorded"
    );
}

/// `facade send <name> <text> -w`: whether it was delivered, and what it said.
fn send(home: &TestHome, name: &str, text: &str) -> (bool, String) {
    let sent = home.run_facade(&["send", name, text, "-w", "-t", &SEND_TIMEOUT.to_string()]);
    (
        sent.status.success(),
        format!("{}{}", stdout(&sent), stderr(&sent)),
    )
}

/// Check two messages and a fresh run in the same session.
#[test]
fn msg_33_only_enter_follows_the_paste_even_after_resume() {
    let home = TestHome::new("probehint");
    let file = keys_file(&home, "muse");
    let id = start(
        &home,
        "muse",
        &[("FAKECLI_HINT", "review my changes")],
        "review my changes",
    );
    report_session(&home, &id, "muse");
    // A delivery receipt can precede the fake CLI's read and submission log.
    let wait_for_submissions = |count| {
        assert!(
            wait_until(LOADED_TIMEOUT, || home.submitted_messages().len() >= count),
            "submissions: {:?}",
            home.submitted_messages()
        );
    };
    let (sent, said) = send(&home, "muse", "first message");
    assert!(sent, "{said}");
    expect_keys(&file, b"\r", "only Enter");
    wait_for_submissions(1);
    let (sent, said) = send(&home, "muse", "second message");
    assert!(sent, "{said}");
    expect_keys(&file, b"\r\r", "two messages");
    assert!(
        wait_until(secs(30), || home.submitted_messages().len() >= 2),
        "the test CLI records both submitted messages"
    );
    let messages = home.submitted_messages();
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(
        messages
            .iter()
            .all(|message| !message.starts_with(' ') && message.contains(" message")),
        "no space of the probe's went in: {messages:?}"
    );
    // A resume is a new launch, with the environment of the command that resumes it.
    home.run_facade_ok(&["stop", "muse"]);
    home.wait_for_agent_end("muse");
    let resumed = home
        .command(&test_binaries().facade)
        .env("PATH", home.path_with_test_programs())
        .env("FAKECLI_KEYS", &file)
        .env("FAKECLI_LOOK", "muse")
        .env("FAKECLI_HINT", "review my changes")
        .args(["resume", "-d", "muse"])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    assert!(wait_for_screen_text(&home, "muse", "❯ review my changes"));
    let (sent, said) = send(&home, "muse", "third message");
    assert!(sent, "{said}");
    expect_keys(&file, b"\r\r\r", "the new run also uses only Enter");
    wait_for_submissions(3);
}

/// Observe the sender queued behind a real draft. Another key arrives while
/// delivery waits. Neither a paste nor any cleanup key may precede it.
#[test]
fn msg_39_a_key_during_a_waiting_send_goes_only_to_the_persons_draft() {
    for sync in ["1", "0"] {
        let home = TestHome::new("probeperson");
        let file = keys_file(&home, "muse");
        let id = start(
            &home,
            "muse",
            &[("FAKECLI_HINT", DRAFT), ("FAKECLI_SYNC", sync)],
            DRAFT,
        );
        let mut wire = connect(&home);
        type_raw(&mut wire, &id, "x");
        assert!(wait_for_screen_text(&home, "muse", "❯ x"));
        let saved = home.run_facade(&["send", "muse", "a message"]);
        assert!(saved.status.success(), "{}", stderr(&saved));
        type_raw(&mut wire, &id, "y");
        assert!(wait_for_screen_text(&home, "muse", "❯ xy"));
        assert_eq!(std::fs::read(&file).unwrap(), b"xy");
        assert!(home.submitted_messages().is_empty());
        type_raw(&mut wire, &id, "\r");
        home.wait_for_terminal_delivery(1);
        assert_eq!(
            home.submitted_messages(),
            ["xy", "📨 Message m1 from command line\na message "]
        );
        expect_keys(&file, b"xy\r\r", "one Enter each, in order");
    }
}
