//! What ends leaves nothing open in the daemon: not the handles of an ended run's terminal, and not
//! the connections that acted for it, however the run ends and whichever daemon and keeper held it.
//! Of its files, a run leaves only its session and its launch notes.
//!
//! Each scenario of the handles ends many and counts the daemon's, which come back to what they were
//! but for the few its threads hold for a while: what one would leave shows as many times.

use std::process::{Output, Stdio};

use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

/// How many agents or Guests a scenario ends.
const MANY: usize = 12;
/// How many relays a run has. Each leaves less than an agent would.
const RELAYS: usize = 24;
/// How many handles may come and go with the daemon's threads.
const PASSING: usize = 10;

const SESSION: &str = "86da4482-2bae-4a45-b193-a5664c19826a";
const ANOTHER_SESSION: &str = "96da4482-2bae-4a45-b193-a5664c19826b";

/// What an ended run leaves of its files.
const KEPT: [&str; 2] = ["launch-notes.json", "session"];
/// The files of a run whose CLI needs none of its own.
const RUNNING: [&str; 4] = [
    "launch-notes.json",
    "resume-token",
    "session",
    "session.lock",
];

fn stop(home: &TestHome, agents: &[String]) {
    for agent in agents {
        home.run_facade_ok(&["stop", agent]);
    }
    wait_for_ends(home, agents);
}

/// Has each CLI end by itself, as Ctrl+D ends it, and waits until each agent ended.
fn exit(home: &TestHome, agents: &[String]) {
    let mut wire = connect(home);
    for agent in agents {
        type_raw(&mut wire, agent, "\x04");
    }
    wait_for_ends(home, agents);
}

fn wait_for_ends(home: &TestHome, agents: &[String]) {
    let ended = |agent: &String| {
        home.agent_record(agent)
            .is_some_and(|record| record["process"] == "ended")
    };
    assert!(
        wait_until(LOADED_TIMEOUT, || agents.iter().all(ended)),
        "each CLI ends: {}",
        home.daemon_log()
    );
}

/// Asks to resume `agent` in the background.
fn ask_to_resume(home: &TestHome, agent: &str) -> Output {
    home.command(&test_binaries().facade)
        .env("PATH", home.path_with_test_programs())
        .args(["resume", "-d", agent])
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// Resumes `agent` in the background.
fn resume(home: &TestHome, agent: &str) {
    let resumed = ask_to_resume(home, agent);
    assert!(
        resumed.status.success(),
        "{}{}",
        stdout(&resumed),
        stderr(&resumed)
    );
}

/// Starts a fake CLI whose session Facade knows, so that it can be resumed.
fn start_with_session(home: &TestHome, name: &str, session: &str) -> String {
    let agent = home.start_named_fake(name, &[("FAKECLI_SESSION", session)]);
    assert!(
        wait_until(LOADED_TIMEOUT, || home
            .agent_record(&agent.id)
            .is_some_and(|record| record["session"] == session)),
        "{name}'s session is recorded"
    );
    agent.id
}

/// Ends the keeper and waits until another holds the CLIs of `agents`.
fn replace_keeper(home: &TestHome, agents: &[String]) {
    let (keeper, _) = home.lock_record("keeper").expect("a running keeper");
    kill_process(keeper);
    let held = |agent: &String| {
        home.keeper_log()
            .contains(&format!("holding {agent}'s CLI"))
    };
    assert!(
        wait_until(LOADED_TIMEOUT, || agents.iter().all(held)),
        "another keeper holds the CLIs: {}",
        home.keeper_log()
    );
}

/// Ends the daemon and waits until another serves.
fn replace_daemon(home: &TestHome) {
    let old = home.kill_daemon();
    home.wait_for_daemon_after(old, LOADED_TIMEOUT)
        .expect("a replacement daemon");
}

/// The daemon's handles once one agent's whole life is over: what it opens once is open.
fn before_agents(home: &TestHome) -> usize {
    connect(home);
    stop(home, &home.start_plain(1));
    home.daemon_handles()
}

#[test]
fn stopped_agents_leave_no_handle_of_their_terminals() {
    let home = TestHome::new("endstop");
    let before = before_agents(&home);
    stop(&home, &home.start_plain(MANY));
    home.expect_daemon_handles(before + PASSING);
}

#[test]
fn agents_that_exit_leave_no_handle_of_their_terminals() {
    let home = TestHome::new("endexit");
    let before = before_agents(&home);
    exit(&home, &home.start_plain(MANY));
    home.expect_daemon_handles(before + PASSING);
}

#[test]
fn resumed_agents_leave_no_handle_of_their_terminals() {
    let home = TestHome::new("endresume");
    let before = before_agents(&home);
    for n in 0..MANY / 2 {
        let session = format!("{}{n:02x}", &SESSION[..SESSION.len() - 2]);
        let agent = [start_with_session(&home, &format!("resumed{n}"), &session)];
        stop(&home, &agent);
        resume(&home, &agent[0]);
        stop(&home, &agent);
    }
    home.expect_daemon_handles(before + PASSING);
}

#[test]
fn agents_another_keeper_took_over_leave_no_handle_of_their_terminals() {
    let home = TestHome::new("endkeeper");
    let before = before_agents(&home);
    let agents = home.start_plain(MANY);
    replace_keeper(&home, &agents);
    stop(&home, &agents);
    home.expect_daemon_handles(before + PASSING);
}

#[test]
fn agents_another_daemon_took_over_leave_no_handle_of_their_terminals() {
    let home = TestHome::new("enddaemon");
    let agents = home.start_plain(MANY);
    replace_daemon(&home);
    let running = home.daemon_handles();
    stop(&home, &agents);
    home.expect_daemon_handles(running - MANY * TERMINAL_HANDLES + PASSING);
}

/// Connections that act for `agent`'s run, as its CLI's MCP servers do. The test closes them, so that
/// the run ends first.
fn relays(home: &TestHome, agent: &str) -> Vec<McpTestClient> {
    (0..RELAYS)
        .map(|_| McpTestClient::relay_configured(home, agent))
        .collect()
}

/// The daemon's handles once a run with a relay is over.
fn before_relays(home: &TestHome) -> usize {
    let agent = [home.start_fake("before").id];
    let relay = McpTestClient::relay_configured(home, &agent[0]);
    stop(home, &agent);
    drop(relay);
    home.daemon_handles()
}

#[test]
fn relays_of_a_stopped_run_leave_no_handle() {
    let home = TestHome::new("relaystop");
    let before = before_relays(&home);
    let agent = [home.start_fake("stopped").id];
    let relays = relays(&home, &agent[0]);
    stop(&home, &agent);
    drop(relays);
    home.expect_daemon_handles(before + PASSING);
}

#[test]
fn relays_of_a_run_that_exits_leave_no_handle() {
    let home = TestHome::new("relayexit");
    let before = before_relays(&home);
    let agent = [home.start_fake("exits").id];
    let relays = relays(&home, &agent[0]);
    exit(&home, &agent);
    drop(relays);
    home.expect_daemon_handles(before + PASSING);
}

#[test]
fn relays_of_a_resumed_agent_s_runs_leave_no_handle() {
    let home = TestHome::new("relayresume");
    let before = before_relays(&home);
    let agent = [start_with_session(&home, "resumed", SESSION)];
    let first = relays(&home, &agent[0]);
    stop(&home, &agent);
    resume(&home, &agent[0]);
    let second = relays(&home, &agent[0]);
    stop(&home, &agent);
    drop((first, second));
    home.expect_daemon_handles(before + PASSING);
}

#[test]
fn relays_of_a_run_another_keeper_took_over_leave_no_handle() {
    let home = TestHome::new("relaykeeper");
    let before = before_relays(&home);
    let agent = [home.start_fake("kept").id];
    let relays = relays(&home, &agent[0]);
    replace_keeper(&home, &agent);
    stop(&home, &agent);
    drop(relays);
    home.expect_daemon_handles(before + PASSING);
}

#[test]
fn relays_of_a_run_another_daemon_took_over_leave_no_handle() {
    let home = TestHome::new("relaydaemon");
    let agent = [home.start_fake("kept").id];
    replace_daemon(&home);
    let before = home.daemon_handles();
    let relays = relays(&home, &agent[0]);
    stop(&home, &agent);
    drop(relays);
    home.expect_daemon_handles(before + PASSING);
}

#[test]
fn guests_that_leave_leave_no_handle() {
    let home = TestHome::new("guestends");
    // A connection keeps the daemon from ending while no Guest is there.
    let _client = connect(&home);
    let guest = || {
        let mut guest = McpTestClient::open_guest(&home, "codex", &[]);
        let listed = guest.call("list_agents", json!({}));
        assert_eq!(listed["status"], "success", "{listed}");
        guest
    };
    drop(guest());
    let before = home.daemon_handles();
    let guests: Vec<_> = (0..MANY).map(|_| guest()).collect();
    drop(guests);
    home.expect_daemon_handles(before + PASSING);
}

/// Has `clis` be the CLIs of the home's settings.
fn set_clis(home: &TestHome, clis: Value) {
    std::fs::write(
        home.path.join("facade.json"),
        json!({ "clis": clis }).to_string(),
    )
    .unwrap();
}

/// The launch notes that `facade inspect` shows for `agent`.
fn launch_notes(home: &TestHome, agent: &str) -> Value {
    home.inspect_agent(agent)["launch_notes"].clone()
}

/// START-19, START-55, START-56. A run of any built-in CLI keeps only its session and launch notes,
/// whether the daemon stops the CLI or the CLI exits on its own. Only the run with a warning shows
/// launch notes, both during the run and after it ends.
#[test]
fn an_ended_run_of_each_cli_keeps_only_its_session_and_launch_notes() {
    const CLIS: [&str; 14] = [
        "claude", "codex", "agy", "muse", "opencode", "pi", "devin", "grok", "kiro-cli", "qoder",
        "omp", "copilot", "kimi", "qwen",
    ];
    let home = TestHome::new("endfiles");
    let entry = json!({ "program": test_binaries().fakecli });
    let entries = CLIS.map(|cli| (cli, entry.clone()));
    let mut clis: Value = entries.into_iter().collect();
    clis["claude"]["args"] = json!(["--settings", "{not json"]);
    set_clis(&home, clis);
    let warning =
        "Kept the CLI's settings because Facade Framework could not add CLI session reporting.";
    let shows_its_notes = |cli: &str, id: &str| {
        let warned = cli == "claude";
        let expected = if warned {
            json!([warning])
        } else {
            Value::Null
        };
        assert_eq!(launch_notes(&home, id), expected, "{cli}");
        let status = home.run_facade_ok(&["status", id]);
        let section = format!("\n\nLaunch notes\n  {warning}");
        assert_eq!(status.contains(&section), warned, "{status}");
        assert_eq!(status.contains("Launch notes"), warned, "{status}");
    };
    let started = CLIS.map(|cli| {
        let id = started_id(&home.run_facade_ok(&["start", "-d", cli]));
        assert!(wait_for_screen_text(&home, &id, "❯"), "{cli}");
        // These read what Facade Framework gives them from their arguments and the project alone.
        let without_files = matches!(cli, "codex" | "muse" | "grok" | "kiro-cli" | "kimi");
        assert_eq!(home.run_files(&id) == RUNNING, without_files, "{cli}");
        shows_its_notes(cli, &id);
        id
    });
    let (stopped, exiting) = started.split_at(CLIS.len() / 2);
    stop(&home, stopped);
    exit(&home, exiting);
    for (cli, id) in CLIS.iter().zip(&started) {
        home.expect_run_files(id, &KEPT);
        shows_its_notes(cli, id);
    }
}

/// START-56: a resume whose CLI cannot be started leaves what the ended run left. The agent
/// resumes once its CLI starts.
#[test]
fn a_resume_that_cannot_start_keeps_only_the_session_and_launch_notes() {
    let home = TestHome::new("endnotstarted");
    let agent = start_with_session(&home, "worker", SESSION);
    assert_ne!(home.run_files(&agent), KEPT);
    let ended = home.run_folder(&agent);
    stop(&home, std::slice::from_ref(&agent));
    let broken = install_broken_program(&home.project);
    set_clis(&home, json!({ "fake": { "program": broken } }));
    let refused = ask_to_resume(&home, &agent);
    let said = stderr(&refused);
    assert!(
        said.contains(&format!("Could not start {}", broken.display())),
        "{said}"
    );
    assert_ne!(home.run_folder(&agent), ended, "the resume wrote its files");
    home.expect_run_files(&agent, &KEPT);
    set_clis(&home, json!({}));
    resume(&home, &agent);
    assert_eq!(home.agent_record(&agent).unwrap()["session"], SESSION);
}

/// START-55, START-56. At startup, the daemon cleans up files from runs that ended with the
/// previous daemon and from a run whose files an earlier version left behind. The warnings remain
/// visible and the agents can resume. If the daemon cannot read an agent's record, it leaves that
/// agent's files in place.
#[test]
fn a_starting_daemon_deletes_the_files_of_ended_runs() {
    let home = TestHome::new("endrestart");
    let ended = start_with_session(&home, "ended", SESSION);
    stop(&home, std::slice::from_ref(&ended));
    let running = start_with_session(&home, "running", ANOTHER_SESSION);
    let unread = home.start_named_fake("unread", &[]).id;
    let given = json!(["A warning from the run's start."]);
    let notes = home.run_folder(&running).join("launch-notes.json");
    std::fs::write(notes, given.to_string()).unwrap();
    home.kill_home_processes();
    assert_ne!(home.run_files(&running), KEPT);
    let store = rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    let broken = "UPDATE agents SET pid = 'unreadable' WHERE agent_id = ?1";
    assert_eq!(store.execute(broken, [&unread]).unwrap(), 1);
    drop(store);
    let earlier = home.run_folder(&ended);
    std::fs::create_dir_all(earlier.join("plugin/hooks")).unwrap();
    for (name, text) in [
        ("mcp.json", "{}"),
        ("plugin/hooks/hooks.json", "{}"),
        ("automatic-trust", ""),
        ("entry-refused", "it is not JSON"),
    ] {
        std::fs::write(earlier.join(name), text).unwrap();
    }

    home.start_facade_with(&[]);
    home.expect_run_files(&running, &KEPT);
    assert_eq!(launch_notes(&home, &running), given);
    home.expect_run_files(&ended, &["entry-refused", KEPT[0], KEPT[1]]);
    let unread = home.run_files(&unread);
    assert!(unread.contains(&"mcp.json".to_string()), "{unread:?}");
    assert_eq!(
        launch_notes(&home, &ended),
        json!(["Could not configure Facade Framework tools for this run: it is not JSON."])
    );
    for (agent, session) in [(&ended, SESSION), (&running, ANOTHER_SESSION)] {
        resume(&home, agent);
        assert_eq!(home.agent_record(agent).unwrap()["session"], session);
        assert!(!home.run_files(agent).contains(&"entry-refused".to_string()));
    }
}
