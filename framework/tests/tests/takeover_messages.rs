//! Messages and tool calls under way while a newer daemon takes over.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};

use facade_scenarios::builds::*;
use facade_scenarios::messages::wait_probed;
use facade_scenarios::notices::says_not_delivered;
use facade_scenarios::serde_json::json;
use facade_scenarios::*;

/// When the first line of `log` that says `text` was written, in milliseconds of its day, as Facade Framework
/// stamps each line: `2026-11-13T22:50:45.971Z daemon[6355] info: …`.
fn logged_at(log: &str, text: &str) -> u64 {
    let line = log
        .lines()
        .find(|line| line.contains(text))
        .unwrap_or_else(|| panic!("no line says {text:?}:\n{log}"));
    let time: Vec<u64> = line
        .get(11..23)
        .unwrap_or(line)
        .split([':', '.'])
        .map(|part| part.parse().unwrap())
        .collect();
    ((time[0] * 60 + time[1]) * 60 + time[2]) * 1000 + time[3]
}

/// The milliseconds from `earlier` to `later`, two times [`logged_at`] read, across midnight too.
fn millis_between(earlier: u64, later: u64) -> u64 {
    (later + 86_400_000 - earlier) % 86_400_000
}

/// A call on a connection that said hello before the drain is refused as `upgrading` and does
/// nothing; a command repeats it at the next daemon, which does it once.
#[test]
fn net_39_a_call_made_while_the_daemon_before_drains_is_refused_and_repeated_at_the_next_daemon() {
    let home = TestHome::new("drainedcall");
    home.start_facade_with(&[("FACADE_TEST_GATES", "upgrade-draining")]);
    home.start_named_fake("w1", &[]);
    // Both say hello before the drain: a client of the test's, and a send held once it has.
    let mut wire = connect(&home);
    let mut send = home.command(&test_binaries().facade);
    send.args(["send", "w1", "during the drain", "-w"])
        .env("FACADE_TEST_GATES", "command-connected");
    let sending = send
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    home.wait_for_gate("command-connected");
    let program = program_of_build(&home, &newer());
    let asking = home
        .command(&program)
        .arg("list")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    home.wait_for_gate("upgrade-draining");
    let refused = wire.call("agent.rename", json!({ "target": "w1", "name": "renamed" }));
    assert_eq!(refused["error"]["data"]["reason"], "upgrading", "{refused}");
    home.release_gate("command-connected");
    // The send's call reaches the daemon before, which refuses it.
    std::thread::sleep(secs(1));
    home.release_gate("upgrade-draining");
    let sent = sending.wait_with_output().unwrap();
    assert!(sent.status.success(), "{}{}", stdout(&sent), stderr(&sent));
    let listed = asking.wait_with_output().unwrap();
    assert!(
        listed.status.success()
            && stderr(&listed).contains(&format!(
                "Updated Facade Framework from {CURRENT_BUILD} to "
            )),
        "{}",
        stderr(&listed)
    );
    let typed = || {
        home.submitted_messages()
            .iter()
            .filter(|submitted| submitted.ends_with("during the drain "))
            .count()
            == 1
    };
    assert!(
        wait_until(secs(10), typed),
        "{:?}",
        home.submitted_messages()
    );
    assert!(
        home.listed_agent("renamed").is_none(),
        "the refused rename did nothing"
    );
}

/// A message whose Enter went as a newer Facade Framework takes over is settled by the daemon before, which
/// reads its agent until the CLI took the message, before the agent goes quiet: the send answers
/// success, and the message is typed once.
#[test]
fn a_message_entered_as_a_newer_facade_takes_over_is_settled_by_the_daemon_before() {
    let home = TestHome::new("enteredthrough");
    home.start_facade_with(&[("FACADE_TEST_GATES", "message-enter")]);
    home.start_named_fake("w1", &[]);
    let mut send = home.command(&test_binaries().facade);
    let sending = send
        .args(["send", "w1", "entered as it takes over", "-w"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The agent is held as its message's Enter goes, and the daemon before hands over meanwhile.
    home.wait_for_gate("message-enter");
    let program = program_of_build(&home, &newer());
    let asking = home
        .command(&program)
        .arg("list")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert!(
        wait_until(secs(10), || home
            .daemon_log()
            .contains(&format!("handing over to build {}", newer()))),
        "{}",
        home.daemon_log()
    );
    std::thread::sleep(std::time::Duration::from_millis(300));
    home.release_gate("message-enter");
    let sent = sending.wait_with_output().unwrap();
    assert!(sent.status.success(), "{}{}", stdout(&sent), stderr(&sent));
    let listed = asking.wait_with_output().unwrap();
    assert!(
        listed.status.success()
            && stderr(&listed).contains(&format!(
                "Updated Facade Framework from {CURRENT_BUILD} to "
            )),
        "{}",
        stderr(&listed)
    );
    let typed = || {
        home.submitted_messages()
            .iter()
            .filter(|submitted| submitted.ends_with("entered as it takes over "))
            .count()
            == 1
    };
    assert!(
        wait_until(secs(10), typed),
        "{:?}",
        home.submitted_messages()
    );
    assert!(
        !home.daemon_log().contains("may still be inside a paste"),
        "{}",
        home.daemon_log()
    );
}

/// A message already waiting for its recipient when the daemon before drains begins no paste in the
/// drain, though the person empties the input meanwhile: the next daemon types it once, and the
/// send answers success.
#[test]
fn msg_42_a_message_waiting_as_the_daemon_before_drains_is_typed_by_the_next_daemon_alone() {
    let home = TestHome::new("waitingdrain");
    home.start_facade_with(&[("FACADE_TEST_GATES", "upgrade-drained")]);
    home.start_named_fake("w1", &[]);
    let mut term = TestTerminal::spawn(
        home.command(&test_binaries().facade).args(["attach", "w1"]),
        100,
        30,
    );
    assert!(
        term.wait_for(secs(10), |text| text.contains("❯")),
        "{}",
        term.text()
    );
    home.run_facade_ok(&["type", "w1", "my draft"]);
    assert!(
        term.wait_for(secs(10), |text| text.contains("❯ my draft")),
        "{}",
        term.text()
    );
    let mut send = home.command(&test_binaries().facade);
    let sending = send
        .args(["send", "w1", "waits through the drain", "-w"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let store = || rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    let kept = || {
        store()
            .query_row("SELECT count(*) FROM messages", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap_or(0)
            == 1
    };
    assert!(wait_until(secs(10), kept), "the send waits on the draft");
    let program = program_of_build(&home, &newer());
    let asking = home
        .command(&program)
        .arg("list")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    home.wait_for_gate("upgrade-drained");
    // The person empties the input in the attached terminal, whose keys reach the agent in the
    // drain; the daemon before reads on and begins no paste. Calls would wait for the next daemon,
    // so the test reads the terminal and the CLI's own log.
    term.send(b"\x03");
    assert!(
        term.wait_for(secs(10), |text| !text.contains("my draft")),
        "{}",
        term.text()
    );
    let pasted =
        || term.text().contains("waits through the drain") || !home.submitted_messages().is_empty();
    assert!(
        !wait_until(secs(2), pasted),
        "a paste began in the drain: {}",
        term.text()
    );
    home.release_gate("upgrade-drained");
    let sent = sending.wait_with_output().unwrap();
    assert!(sent.status.success(), "{}{}", stdout(&sent), stderr(&sent));
    let listed = asking.wait_with_output().unwrap();
    assert!(
        listed.status.success()
            && stderr(&listed).contains(&format!(
                "Updated Facade Framework from {CURRENT_BUILD} to "
            )),
        "{}",
        stderr(&listed)
    );
    let typed = || {
        home.submitted_messages()
            .iter()
            .filter(|submitted| submitted.ends_with("waits through the drain "))
            .count()
            == 1
    };
    assert!(
        wait_until(secs(10), typed),
        "{:?}",
        home.submitted_messages()
    );
    assert!(
        !home.daemon_log().contains("may still be inside a paste"),
        "{}",
        home.daemon_log()
    );
    term.send(b"\x1d");
    assert!(
        term.wait_exit(secs(5))
            .is_some_and(|status| status.success()),
        "Ctrl-] detaches: {}",
        term.text()
    );
}

/// A pending Inbox send keeps its asynchronous notice across a compatible daemon takeover.
#[test]
fn a_pending_inbox_send_keeps_its_failure_notice_through_takeover() {
    let home = TestHome::new("takeover-send-notice");
    let keys = home.folder().join("keys");
    let worker = home.start_named_fake("worker", &[("FAKECLI_KEYS", keys.to_str().unwrap())]);
    let boss = home.start_named_fake("boss", &[]);
    let before = home.hello_result().expect("the original daemon answers");
    let original_daemon = home.daemon().unwrap();
    let original_keeper = keeper(&home);
    home.run_facade_ok(&["type", &worker.address, "my draft"]);
    assert!(wait_for_screen_text(&home, &worker.address, "❯ my draft"));
    let mut tools = McpTestClient::open_configured(&home, &boss.id);
    let admitted = tools.call(
        "send_message",
        json!({ "to": worker.address, "text": "explain the next step" }),
    );
    assert_eq!(admitted["status"], "success", "{admitted}");
    assert_eq!(
        admitted["data"]["delivery"], "waiting_in_inbox",
        "{admitted}"
    );
    let message = admitted["data"]["id"].as_str().unwrap();
    let (_, host) = worker.address.split_once('@').unwrap();
    assert_eq!(message, format!("m1@{host}"));

    wait_probed(&home, 1, &keys, 1);
    assert!(home.submitted_messages().is_empty());

    let new_build = newer();
    let upgraded = home
        .command(program_of_build(&home, &new_build))
        .arg("list")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        upgraded.status.success()
            && stderr(&upgraded).contains(&format!(
                "Updated Facade Framework from {CURRENT_BUILD} to "
            )),
        "{}\n{}\n{}",
        stderr(&upgraded),
        home.daemon_log(),
        home.keeper_log()
    );
    let after = home.hello_result().expect("the replacement daemon answers");
    assert_eq!(after["api_version"], before["api_version"], "{after}");
    assert_eq!(after["build"], new_build, "{after}");
    assert_ne!(home.daemon().unwrap(), original_daemon, "{after}");
    assert_eq!(keeper(&home), original_keeper);
    assert!(alive(&boss.process) && alive(&worker.process));
    assert!(home.screen(&worker.address).contains("❯ my draft"));
    assert!(home.submitted_messages().is_empty());

    // The replacement daemon probes the draft too. An end during that is unconfirmed (MSG-23).
    wait_probed(&home, 1, &keys, 2);
    // Ending the recipient now reports the pending message in the replacement daemon.
    home.run_facade_ok(&["stop", &worker.address]);
    assert!(alive(&boss.process), "the original sender remains live");
    assert!(
        wait_until(secs(10), || !home.submitted_messages().is_empty()),
        "no notice for admitted {message} after the compatible takeover:\n{}\n{}",
        home.daemon_log(),
        home.keeper_log()
    );
    assert!(!wait_until(secs(2), || home.submitted_messages().len() > 1));
    let terminal = home.submitted_messages();
    assert_eq!(terminal.len(), 1, "{terminal:?}");
    // MSG-16. The notice appears in the history only after the daemon confirms delivery.
    home.wait_for_terminal_delivery(2);
    let read = tools.call("read_messages", json!({ "last": 10 }));
    assert_eq!(read["status"], "success", "{read}");
    let rows = read["data"]["messages"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{read}");
    assert_eq!(rows[0]["from"], "facade", "{read}");
    let inbox = rows[0]["text"].as_str().unwrap();
    let to = format!("worker ({})", worker.address);
    for text in [terminal[0].as_str(), inbox] {
        assert!(says_not_delivered(text, message, &to), "{text}");
    }
}

/// Sends waiting on their recipient's draft when a newer Facade Framework takes over are typed once after it:
/// MCP acknowledges inbox admission while the Shell call waits for terminal delivery.
/// The old daemon's drain leaves the saved messages for the replacement.
#[test]
fn sends_waiting_through_a_takeover_are_typed_once_and_answered() {
    let home = TestHome::new("takeoversends");
    let worker = home.start_named_fake("worker", &[]);
    let boss = home.start_named_fake("boss", &[]);
    home.run_facade_ok(&["type", "worker", "my draft"]);
    assert!(
        wait_until(secs(10), || home.screen("worker").contains("❯ my draft")),
        "{}",
        home.screen("worker")
    );
    let mut boss = McpTestClient::open_configured(&home, &boss.id);
    let tool = boss.send(
        "tools/call",
        json!({
            "name": "send_message",
            "arguments": {
                "to": worker.address, "text": "from the tool",
            },
        }),
    );
    let command = home
        .command(&test_binaries().facade)
        .args(["send", "worker", "from the command", "-w"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let store = || rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    let kept = || {
        store()
            .query_row("SELECT count(*) FROM messages", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap_or(0)
            == 2
    };
    assert!(wait_until(secs(10), kept), "both sends wait on the draft");
    let program = program_of_build(&home, &newer());
    let listed = home
        .command(&program)
        .arg("list")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        listed.status.success()
            && stderr(&listed).contains(&format!(
                "Updated Facade Framework from {CURRENT_BUILD} to "
            )),
        "{}",
        stderr(&listed)
    );
    // The drain does not wait for the sends: the old daemon ends well within its 3 seconds of
    // handing over.
    let handing = logged_at(
        &home.daemon_log(),
        &format!("handing over to build {}", newer()),
    );
    let ended = millis_between(handing, logged_at(&home.keeper_log(), "ended with code 0"));
    assert!(
        ended < 2500,
        "the old daemon ended {ended} ms after handing over"
    );
    home.release_recovered_draft("worker", "my draft");
    let answered = boss
        .answer(tool, secs(30))
        .expect("the tool's call is answered");
    assert_eq!(
        answered["result"]["structuredContent"]["status"], "success",
        "{answered}"
    );
    let sent = command.wait_with_output().unwrap();
    assert!(sent.status.success(), "{}{}", stdout(&sent), stderr(&sent));
    // Count submitted body lines, regardless of how many messages share a paste.
    let typed = |text: &str| {
        home.submitted_messages()
            .iter()
            .flat_map(|submitted| submitted.lines())
            .filter(|line| line.trim_end() == text)
            .count()
    };
    assert!(
        wait_until(secs(10), || typed("from the tool") == 1
            && typed("from the command") == 1),
        "{:?}",
        home.submitted_messages()
    );
}

#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the test gates of debug builds")]
fn relay_keeps_the_original_answers_to_a_committed_read_and_key_during_upgrade() {
    let home = TestHome::new("relay-effects");
    home.start_facade_with(&[("FACADE_TEST_GATES", "mcp-inbox-answer,before-type-input")]);
    let key_log = home.project.join("keys");
    let reader = home.start_named_fake("reader", &[]);
    let target = home.start_named_fake("target", &[("FAKECLI_KEYS", key_log.to_str().unwrap())]);
    // Deliver a message first so the typist knows where the input box is. It then waits for the
    // draft to clear (MSG-29). Otherwise it would probe the box with 📨 (MSG-33), hiding the next
    // message from `read_messages` while the paste is pending (MSG-16).
    home.run_facade_ok(&["send", "reader", "store the box", "-w"]);
    home.release_gate("before-type-input");
    home.run_facade_ok(&["type", "reader", "hold the inbox"]);
    assert!(wait_until(secs(10), || home
        .screen("reader")
        .contains("hold the inbox")));
    for kind in ["reached", "release"] {
        std::fs::remove_file(
            home.path
                .join(format!("framework/{kind}-before-type-input")),
        )
        .unwrap();
    }
    home.run_facade_ok(&["send", "reader", "the committed page"]);
    let old_relay = std::env::var_os("FACADE_TEST_PREVIOUS_MCP").map(PathBuf::from);
    let open = |agent| match &old_relay {
        Some(program) => McpTestClient::open_from(&home, agent, program),
        None => McpTestClient::open_configured(&home, agent),
    };
    let mut inbox = open(&reader.id);
    let mut console = open(&target.id);
    inbox.write(r#"{"jsonrpc":"2.0","id":"\u0070age","method":"tools/call","params":{"name":"read_messages","arguments":{}}}"#);
    home.wait_for_gate("mcp-inbox-answer");
    let key = json!({
        "jsonrpc": "2.0", "id": "key", "method": "tools/call",
        "params": { "name": "press_keys", "arguments": { "agent": target.address, "keys": ["X"] } },
    });
    console.write(
        &key.to_string()
            .replacen(r#""id":"key""#, r#""id":"\u006bey""#, 1),
    );
    home.wait_for_gate("before-type-input");
    let build = newer();
    let replacement = program_of_build(&home, &build);
    let requesting = home
        .command(&replacement)
        .arg("list")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    home.wait_for_gate("upgrade-relay-preparing");
    home.release_gate("before-type-input");
    home.release_gate("mcp-inbox-answer");
    let replaced = requesting.wait_with_output().unwrap();
    assert!(replaced.status.success(), "{}", stderr(&replaced));
    assert_eq!(home.hello_result().unwrap()["build"], build);
    assert_eq!(
        inbox.call("read_messages", json!({}))["data"]["messages"],
        json!([])
    );
    let (pages, _) = inbox.close(secs(10));
    let page: Vec<_> = pages
        .iter()
        .filter(|answer| answer["id"] == "page")
        .collect();
    assert_eq!(page.len(), 1, "{pages:?}");
    assert_eq!(
        page[0]["result"]["structuredContent"]["data"]["messages"][0]["text"],
        "the committed page"
    );
    let (keys, _) = console.close(secs(10));
    let key: Vec<_> = keys.iter().filter(|answer| answer["id"] == "key").collect();
    assert_eq!(key.len(), 1, "{keys:?}");
    assert_eq!(key[0]["result"]["structuredContent"]["status"], "success");
    assert_eq!(
        std::fs::read(&key_log)
            .unwrap()
            .iter()
            .filter(|byte| **byte == b'X')
            .count(),
        1
    );
}

#[test]
fn a_relay_v1_confirms_closing_with_equivalent_json() {
    let home = TestHome::new("relay-closing-v1");
    let agent = home.start_named_fake("agent", &[]);
    let mut relay = McpTestClient::relay_configured(&home, &agent.id);
    let replacement = newer();
    let program = program_of_build(&home, &replacement);
    let mut requester = connect(&home);
    let request = requester.send(
        "call",
        json!({ "op": "daemon.upgrade", "args": {
            "build": replacement, "program": program,
            "daemon_api_versions": [1], "keeper_api_versions": [1],
        } }),
    );
    let closing = relay
        .wait_for_frame(secs(8), |frame| frame["method"] == "closing")
        .expect("the old daemon sent closing");
    assert_eq!(closing["params"]["build"], replacement);
    relay.write(r#"  { "params" : {}, "method" : "clo\u0073ing", "jsonrpc" : "2.0" }  "#);
    let upgraded = requester.wait_for_response(request, secs(8)).unwrap();
    assert!(upgraded.get("result").is_some(), "{upgraded}");
}

fn connect_relay_peer(local: &TestHome, remote: &TestHome) -> (DaemonTestClient, DaemonTestClient) {
    let binaries = test_binaries();
    install_machine_ssh(
        &[("sender", local), ("recipient", remote)],
        &binaries.facade,
    );
    let local_connection = connect(local);
    let remote_connection = connect(remote);
    for (home, name) in [(local, "sender"), (remote, "recipient")] {
        let hello = home.hello_result().unwrap();
        let id = hello["machine_id"].as_str().unwrap().replace('-', "");
        home.run_facade_ok(&["machine", "rename", &id, name]);
    }
    local.run_facade_ok(&[
        "machine",
        "add",
        "--home",
        remote.path.to_str().unwrap(),
        "recipient",
    ]);
    (local_connection, remote_connection)
}

#[test]
fn a_remote_relay_send_keeps_its_receipt_through_handover() {
    let local = TestHome::new("relay-remote-origin");
    let remote = TestHome::new("relay-remote-recipient");
    let _connections = connect_relay_peer(&local, &remote);
    let sender = local.start_named_fake("sender", &[]);
    let worker = remote.start_named_fake("worker", &[]);
    // MSG-29, MSG-33. A first message stores the box, so that the next waits for the draft to go,
    // however long that takes. Without a stored box it would probe once, and never again.
    remote.run_facade_ok(&["send", &worker.address, "store the box", "-w"]);
    type_raw(
        &mut connect(&remote),
        &worker.address,
        "hold the remote delivery",
    );
    assert!(wait_until(secs(8), || remote
        .screen(&worker.address)
        .contains("❯ hold the remote delivery")));

    let mut relay = McpTestClient::open_configured(&local, &sender.id);
    let text = "saved remotely before takeover";
    let waiting = relay.send(
        "tools/call",
        json!({
            "name": "send_message", "arguments": {
                "to": worker.address, "text": text,
            },
        }),
    );
    let db = rusqlite::Connection::open(remote.path.join("framework/facade.db")).unwrap();
    let mut saved = None;
    assert!(wait_until(secs(8), || {
        saved = db
            .query_row(
                "SELECT number, request_id FROM messages WHERE text = ?1 AND status = 'pending'",
                [text],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .ok();
        saved.is_some()
    }));
    let (number, request_id) = saved.expect("the peer saved the request");

    let admitted = relay.tool_answer(waiting);
    assert_eq!(admitted["status"], "success", "{admitted}");
    assert_eq!(
        admitted["data"]["delivery"], "waiting_in_inbox",
        "{admitted}"
    );
    let replacement = newer();
    let program = program_of_build(&local, &replacement);
    let upgraded = local.command(&program).arg("list").output().unwrap();
    assert!(upgraded.status.success(), "{}", stderr(&upgraded));
    assert_eq!(local.hello_result().unwrap()["build"], replacement);
    remote.erase_typed(&worker.address, "hold the remote delivery");
    assert!(wait_until(secs(10), || remote
        .submitted_messages()
        .iter()
        .filter(|message| message.contains(text))
        .count()
        == 1));
    let mut receipts = db
        .prepare("SELECT number, withdrawn FROM messages WHERE request_id = ?1")
        .unwrap();
    let receipts = receipts
        .query_map([request_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    assert_eq!(receipts[0], (number, false));
}

#[test]
fn net_31_a_remote_start_replayed_after_its_deadline_answers_only_a_saved_receipt() {
    let local = TestHome::new("relay-start-origin");
    let remote = TestHome::new("relay-start-destination");
    let _connections = connect_relay_peer(&local, &remote);
    let sender = local.start_named_fake("sender", &[]);
    let now = facade_base::process::monotonic_now();
    let past = now.saturating_sub(31_000_000_000);
    let start = |relay: &mut McpTestClient, id: u64, at: u64, replay: &str, name: &str| {
        relay.write(&json!({
            "relay_request": { "first_line_ns": at, "replay": replay, "cancelled": false },
            "request": { "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
                "name": "start_agent", "arguments": {
                    "machine": "recipient", "cli": "fake", "name": name, "folder": remote.project,
                },
            } },
        }).to_string());
    };
    let mut relay = McpTestClient::relay_configured(&local, &sender.id);
    start(&mut relay, 90, now, "first", "already-started");
    let db = rusqlite::Connection::open(remote.path.join("framework/facade.db")).unwrap();
    let mut original = None;
    assert!(
        wait_until(secs(10), || {
            original = db
                .query_row(
                    "SELECT agent_id, request_id FROM agents WHERE name = 'already-started'",
                    [],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .ok();
            original.is_some()
        }),
        "the start was saved on the destination"
    );
    let (agent_id, request_id) = original.unwrap();
    drop(relay);

    let mut relay = McpTestClient::relay_configured(&local, &sender.id);
    start(&mut relay, 90, past, "interrupted", "already-started");
    let repeated = relay
        .answer(90, secs(8))
        .expect("the expired retry's answer");
    let repeated = &repeated["result"]["structuredContent"];
    assert_eq!(repeated["status"], "success", "{repeated}");
    assert_eq!(
        repeated["data"]["id"],
        format!("{agent_id}@recipient"),
        "{repeated}"
    );
    start(&mut relay, 91, past, "interrupted", "too-late");
    let missing = relay.tool_answer(91);
    assert_eq!(missing["reason"], "timeout", "{missing}");
    let saved: (i64, String) = db
        .query_row("SELECT count(*), request_id FROM agents", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(
        saved,
        (1, request_id),
        "the expired requests made no new start"
    );
}

#[test]
fn a_relay_that_has_not_confirmed_closing_keeps_the_old_daemon_selected() {
    let home = TestHome::new("relay-confirmation");
    let agent = home.start_named_fake("agent", &[]);
    let daemon = home.daemon().unwrap();
    let mut relay = McpTestClient::relay_configured(&home, &agent.id);
    let replacement = newer();
    let program = program_of_build(&home, &replacement);
    let mut requester = connect(&home);
    let before = home.hello_result().unwrap();
    let refused = requester.call(
        "daemon.upgrade",
        json!({
            "build": replacement, "program": program,
            "daemon_api_versions": [1], "keeper_api_versions": [1],
        }),
    );
    assert_eq!(
        refused["error"]["data"]["reason"], "unavailable",
        "{refused}"
    );
    assert_eq!(home.daemon().unwrap(), daemon);
    assert_eq!(home.hello_result().unwrap()["build"], before["build"]);
    relay.write(r#"{"jsonrpc":"2.0","method":"closing","params":{}}"#);
    drop(relay);
    home.run_facade_ok(&["send", "agent", "still serving", "-w"]);
    let replaced = home
        .command(&program)
        .arg("list")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(replaced.status.success(), "{}", stderr(&replaced));
    assert_eq!(home.hello_result().unwrap()["build"], replacement);
    assert_ne!(home.daemon().unwrap(), daemon);
}

#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the test gates of debug builds")]
fn msg_5_relay_replays_sends_in_order() {
    let home = TestHome::new("relay-order-cancel");
    home.start_facade_with(&[(
        "FACADE_TEST_GATES",
        "mcp-send-before-resolve,upgrade-before-end",
    )]);
    let sender = home.start_named_fake("sender", &[]);
    let target = home.start_named_fake("target", &[]);
    home.run_facade_ok(&["type", "target", "keep all delivery waiting"]);
    assert!(wait_until(secs(10), || home
        .screen("target")
        .contains("keep all delivery waiting")));
    let mut relay = McpTestClient::open_configured(&home, &sender.id);
    let send = |to: &str, text: &str| json!({"name": "send_message", "arguments": {"to": to, "text": text}});
    let first = relay.send("tools/call", send("target", "first in relay order"));
    home.wait_for_gate("mcp-send-before-resolve");
    let second = relay.send("tools/call", send(&target.address, "second in relay order"));
    let replacement = program_of_build(&home, &newer());
    let requesting = home
        .command(&replacement)
        .arg("list")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    home.wait_for_gate("upgrade-before-end");
    home.release_gate("mcp-send-before-resolve");
    home.release_gate("upgrade-before-end");
    let replaced = requesting.wait_with_output().unwrap();
    assert!(replaced.status.success(), "{}", stderr(&replaced));
    let received = [relay.tool_answer(first), relay.tool_answer(second)];
    for receipt in &received {
        assert_eq!(receipt["status"], "success", "{receipt}");
    }
    home.release_recovered_draft("target", "keep all delivery waiting");
    assert!(wait_until(secs(10), || home.submitted_messages().len() == 2));
    let received: Vec<_> = home
        .submitted_messages()
        .iter()
        .map(|message| message.lines().last().unwrap().to_string())
        .collect();
    // Each single-line message paste includes one trailing space in the terminal.
    assert_eq!(
        received,
        ["first in relay order ", "second in relay order "]
    );
}

/// Messages sent without pause through facade-mcp and `facade send` while a newer Facade Framework
/// takes over are all answered and typed once each. One agent holds a draft, and a message to it
/// from each way of sending waits through the takeover. After the draft is cleared, the typist
/// submits each waiting message exactly once, even without a stored box for that agent (MSG-33).
/// Every CLI and the keeper keep their processes, and a new daemon serves. The longest wait between
/// two deliveries of the messages sent without pause, the takeover's pause, stays under 8 seconds:
/// the old daemon hands over within 4.8 seconds (its drain, 3, its agents going quiet, 0.5 twice,
/// its connections' `closing`, 0.3, and the attached terminals' last keys, 0.5), the keeper starts
/// the new one after 0.5 seconds, and the new daemon gets 2.7 seconds to load its 100 agents and
/// deliver again, where it takes under a second on a fast machine and on Linux with half a CPU.
/// Both builds' programs are copies, as release builds install them.
#[test]
fn messages_sent_through_a_takeover_arrive_once_each_after_a_short_pause() {
    const AGENTS: usize = 100;
    let home = TestHome::new("takeoverload");
    let detached = home
        .command(&test_binaries().facade)
        .args(["daemon", "--detach"])
        .env_remove("FACADE_TEST_LINK_PROGRAMS")
        .output()
        .unwrap();
    assert!(detached.status.success(), "{}", stderr(&detached));
    let agents: Vec<TestAgent> = (0..AGENTS)
        .map(|n| {
            let name = format!("w{n}");
            let agent = home.start_named_fake(&name, &[("FAKECLI_STATUS", "1")]);
            // START-44, START-63: readiness releases the slot before the next start.
            assert!(
                wait_until(LOADED_TIMEOUT, || {
                    home.agent_from_watch(&name)
                        .is_some_and(|agent| agent["state"] == "idle")
                }),
                "{name} must be idle: {:?}",
                home.agent_from_watch(&name)
            );
            home.wait_for_relay(&name);
            agent
        })
        .collect();
    let (before, daemon) = (keeper(&home), home.daemon().unwrap());
    // The last agent holds a draft, so the messages to it wait, and the messages sent without pause
    // go to the others.
    let held = format!("w{}", AGENTS - 1);
    home.run_facade_ok(&["type", &held, "my draft"]);
    assert!(
        wait_until(secs(10), || home.screen(&held).contains("❯ my draft")),
        "{}",
        home.screen(&held)
    );
    let mut waiting_tool = McpTestClient::open(&home, "a2");
    let waiting_call = waiting_tool.send(
        "tools/call",
        json!({
            "name": "send_message",
            "arguments": {
                "to": agents[AGENTS - 1].address, "text": "waiting by the tool",
            },
        }),
    );
    let waiting_command = home
        .command(&test_binaries().facade)
        .args(["send", &held, "waiting by the command", "-w"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let store = || rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    let kept = || {
        store()
            .query_row("SELECT count(*) FROM messages", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap_or(0)
            == 2
    };
    assert!(
        wait_until(secs(10), kept),
        "both messages to {held} wait on its draft"
    );
    let program = program_of_build(&home, &newer());
    let sending = AtomicBool::new(true);
    let (listed, by_tool, by_command) = std::thread::scope(|scope| {
        let tool = scope.spawn(|| {
            let mut client = McpTestClient::open(&home, "a1");
            let mut sent = Vec::new();
            while sending.load(Ordering::SeqCst) {
                let text = format!("tool {}", sent.len());
                let answer = client.call(
                    "send_message",
                    json!({
                        "to": agents[1 + sent.len() % (AGENTS - 2)].address, "text": text,
                    }),
                );
                sent.push((text, answer));
            }
            sent
        });
        let command = scope.spawn(|| {
            let mut sent = Vec::new();
            while sending.load(Ordering::SeqCst) {
                let text = format!("command {}", sent.len());
                let output = home.run_facade(&[
                    "send",
                    &format!("w{}", 1 + sent.len() % (AGENTS - 2)),
                    &text,
                    "-w",
                ]);
                sent.push((text, output.status.success(), stderr(&output)));
            }
            sent
        });
        std::thread::sleep(secs(2));
        let listed = home
            .command(&program)
            .arg("list")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        std::thread::sleep(secs(2));
        // The senders stop whatever the takeover answered: a failed one is told after them, not
        // waited for forever.
        sending.store(false, Ordering::SeqCst);
        (listed, tool.join().unwrap(), command.join().unwrap())
    });
    assert!(
        listed.status.success()
            && stderr(&listed).contains(&format!(
                "Updated Facade Framework from {CURRENT_BUILD} to "
            )),
        "{}",
        stderr(&listed)
    );
    let failed: Vec<_> = by_tool
        .iter()
        .filter(|(_, answer)| answer["status"] != "success")
        .collect();
    assert!(failed.is_empty(), "{failed:?}");
    let failed: Vec<_> = by_command.iter().filter(|(_, ok, _)| !ok).collect();
    assert!(failed.is_empty(), "{failed:?}");
    // Ctrl+C clears the draft so both waiting messages and the next one can go through.
    home.release_recovered_draft(&held, "my draft");
    let answered = waiting_tool
        .answer(waiting_call, secs(30))
        .expect("the waiting tool call is answered");
    assert_eq!(
        answered["result"]["structuredContent"]["status"], "success",
        "{answered}"
    );
    let sent = waiting_command.wait_with_output().unwrap();
    assert!(sent.status.success(), "{}{}", stdout(&sent), stderr(&sent));
    let resent = home.run_facade(&["send", &held, "after the draft", "-w"]);
    assert!(
        resent.status.success(),
        "{}{}",
        stdout(&resent),
        stderr(&resent)
    );
    let read_log = || -> Vec<facade_scenarios::serde_json::Value> {
        std::fs::read_to_string(&home.fake_log)
            .unwrap()
            .lines()
            .filter_map(|line| facade_scenarios::serde_json::from_str(line).ok())
            .collect()
    };
    let typed = |log: &[facade_scenarios::serde_json::Value], text: &str| {
        log.iter()
            .filter(|entry| {
                entry["text"]
                    .as_str()
                    .is_some_and(|typed| typed.ends_with(&format!("\n{text} ")))
            })
            .count()
    };
    let waited = |text: &str| {
        read_log()
            .iter()
            .filter_map(|entry| {
                entry["text"]
                    .as_str()
                    .map(|typed| typed.matches(text).count())
            })
            .sum::<usize>()
    };
    assert!(
        wait_until(secs(10), || waited("after the draft") == 1),
        "{:?}",
        home.submitted_messages()
    );
    assert_eq!(
        (
            waited("waiting by the tool"),
            waited("waiting by the command")
        ),
        (1, 1),
        "{:?}",
        home.submitted_messages()
    );
    // The tool receipts above confirm admission. Wait for terminal delivery before counting.
    assert!(wait_until(secs(10), || {
        let log = read_log();
        by_tool.iter().all(|(text, _)| typed(&log, text) > 0)
    }));
    let log = read_log();
    for text in by_tool
        .iter()
        .map(|(text, _)| text)
        .chain(by_command.iter().map(|(text, _, _)| text))
    {
        assert_eq!(typed(&log, text), 1, "{text} typed once");
    }
    let without_pause = |entry: &&facade_scenarios::serde_json::Value| {
        entry["text"]
            .as_str()
            .and_then(|text| text.rsplit('\n').next())
            .is_some_and(|last| last.starts_with("tool ") || last.starts_with("command "))
    };
    let mut at: Vec<u64> = log
        .iter()
        .filter(without_pause)
        .filter_map(|entry| entry["at"].as_u64())
        .collect();
    at.sort_unstable();
    let gap = at
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .max()
        .unwrap_or(0);
    eprintln!(
        "{} messages through the takeover; the longest wait between two deliveries was {gap} ms",
        at.len()
    );
    assert!(
        gap < 8000,
        "the longest wait between two deliveries was {gap} ms; the daemons' log:\n{}",
        home.daemon_log()
    );
    assert!(
        agents.iter().all(|agent| alive(&agent.process)),
        "every CLI runs on"
    );
    for build in [CURRENT_BUILD.to_string(), newer()] {
        let program = home
            .path
            .join("framework")
            .join("bin")
            .join(build)
            .join(program_name("facade"));
        assert!(
            !std::fs::symlink_metadata(&program)
                .unwrap()
                .file_type()
                .is_symlink(),
            "{} is a copy",
            program.display()
        );
    }
    let hello = home.hello_result().unwrap();
    assert_eq!(
        (hello["keeper"]["pid"].as_u64(), hello["build"].as_str()),
        (Some(before.pid as u64), Some(newer().as_str()))
    );
    assert_ne!(home.daemon().unwrap(), daemon);
}
