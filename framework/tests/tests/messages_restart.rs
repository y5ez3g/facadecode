//! Message recovery after a daemon crash or takeover. These scenarios check which messages the
//! typist must type exactly once and which it must leave alone (MSG-41).

use std::process::Stdio;

use facade_scenarios::messages::*;
use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

/// The receipt of a send repeated by its request ID on a new connection, after the first call was
/// cut off: it joins the message's delivery or answers what became of it.
fn repeat_send(home: &TestHome, to: &str, text: &str, request: &str) -> Value {
    let repeated = connect(home).call(
        "agent.send",
        json!({ "to": to, "text": text, "request_id": request }),
    );
    assert_eq!(repeated["result"]["repeated"], true, "{repeated}");
    repeated["result"].clone()
}

/// Message records live in the daemon's memory, but their numbers come from the store: a new daemon
/// never gives one twice.
#[test]
fn message_numbers_are_never_given_twice_across_daemons() {
    let home = TestHome::new("sendnumbers");
    let worker = home.start_named_fake("worker", &[]);
    assert_eq!(
        home.run_facade_ok(&["send", "worker", "first", "-w"])
            .trim(),
        delivered(&home, &worker.id, "m1")
    );
    let old = home.kill_daemon();
    home.wait_for_daemon_after(old, secs(30))
        .expect("a replacement daemon");
    assert_eq!(
        home.run_facade_ok(&["send", "worker", "second", "-w"])
            .trim(),
        delivered(&home, &worker.id, "m2")
    );
}

/// How long the store gives message `number` to be delivered: from its send to its deadline, which
/// it keeps while the message is pending. A send's receipt omits the deadline once it is settled.
fn time_to_deliver(home: &TestHome, number: u64) -> Option<std::time::Duration> {
    let connection = rusqlite::Connection::open(home.path.join("framework/facade.db")).ok()?;
    let (at, deadline): (String, String) = connection
        .query_row(
            "SELECT at, deadline FROM messages WHERE number = ?1",
            [number as i64],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok()?;
    let time = |iso: &str| facade_base::time::parse_iso_time(iso);
    time(&deadline)?.duration_since(time(&at)?).ok()
}

/// Waits until the daemon stopped itself at debug pause point `point`, kills it there as a crash
/// would, and waits for the next daemon the keeper starts.
fn crash_at(home: &TestHome, point: &str) {
    assert!(
        wait_until(secs(30), || home
            .path
            .join(format!("framework/paused-at-{point}"))
            .exists()),
        "the daemon did not reach {point}: {}",
        home.daemon_log()
    );
    let (pid, _) = home
        .lock_record("daemon")
        .expect("the daemon's lock record");
    let daemon = process_identity(pid);
    kill_process(pid);
    home.wait_for_daemon_after(daemon, secs(30))
        .expect("the keeper starts the next daemon");
}

/// Messages outlive their daemon. A read message and a typed one keep what became of them across a
/// crash, the inbox pages on from a message read before, and numbers go on. A message to a custom
/// program is refused before it is kept or numbered.
#[test]
fn msg_8_messages_and_what_became_of_them_outlive_their_daemon() {
    let home = TestHome::new("restartkept");
    // A send, a crash and the next daemon's recovery can take a loaded machine longer than a send's
    // 29.5 seconds.
    home.start_facade_with(&[("FACADE_TEST_DELIVERY_MS", "120000")]);
    let worker = home.start_named_fake("worker", &[]);
    let mut wire = connect(&home);
    start_script(&mut wire, &home, "plain", "sleep 600");
    type_draft(&home, "worker", "my draft");
    let mut tools = tools_of(&home, &worker.id);
    let read = begin_send(&home, "worker", "read me", None);
    wait_pending(&home, 1);
    assert_eq!(ids(&read_messages(&mut tools, json!({}))), ["m1"]);
    assert_eq!(delivery_of(&read.receipt()).3, "read");
    home.erase_typed("worker", "my draft");
    assert_eq!(
        home.run_facade_ok(&["send", "worker", "typed", "-w"])
            .trim(),
        delivered(&home, &worker.id, "m2")
    );
    let refused = wire.call("agent.send", json!({ "to": "plain", "text": "no reader" }));
    assert_eq!(error_reason(&refused), "unsupported", "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("cannot receive messages"),
        "{refused}"
    );
    let before = read_messages(&mut tools, json!({ "last": 10 }));
    assert_eq!(ids(&before), ["m1", "m2"]);
    drop(tools);
    crash(&home);
    let mut tools = tools_of(&home, &worker.id);
    assert_eq!(
        read_messages(&mut tools, json!({ "last": 10 })),
        before,
        "every message as it was"
    );
    assert_eq!(
        ids(&read_messages(&mut tools, json!({ "after": "m1" }))),
        ["m2"]
    );
    // The daemon the keeper started after the crash gives a send the test's two minutes too, as a
    // draft holds it pending.
    type_draft(&home, "worker", "a draft");
    let after = begin_send(&home, "worker", "after", None);
    let mut given = None;
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            given = time_to_deliver(&home, 3);
            given.is_some()
        }),
        "#m3 is kept pending: {:?}",
        kept(&home, 3)
    );
    assert!(
        given.is_some_and(|given| given > secs(119) && given < secs(121)),
        "#m3 had {given:?} to be delivered"
    );
    home.erase_typed("worker", "a draft");
    let receipt = after.receipt();
    assert_eq!(
        (&receipt["id"], delivery_of(&receipt)),
        (&json!(receipt_id(&home, &worker.id, "m3")), typed_in()),
        "{receipt}"
    );
}

/// A message waiting behind a draft when its daemon crashes is typed by the next daemon once the
/// person clears the draft, once and within the original deadline. Its send, cut off,
/// is repeated by its request ID and answers what became of it.
#[test]
fn a_message_waiting_when_its_daemon_crashes_is_typed_once_by_the_next() {
    let home = TestHome::new("restartwaiting");
    home.start_named_fake("worker", &[]);
    type_draft(&home, "worker", "my draft");
    let send = begin_send(&home, "worker", "hello", Some("r1"));
    wait_pending(&home, 1);
    crash(&home);
    drop(send);
    home.release_recovered_draft("worker", "my draft");
    let receipt = repeat_send(&home, "worker", "hello", "r1");
    assert_eq!(delivery_of(&receipt), typed_in(), "{receipt}");
    assert_eq!(
        home.submitted_messages(),
        ["📨 Message m1 from command line\nhello "],
        "typed once"
    );
    let time = |field: &Value| facade_base::time::parse_iso_time(field.as_str().unwrap()).unwrap();
    let deadline = time(&receipt["message"]["at"]) + std::time::Duration::from_millis(29_500);
    assert!(
        time(&receipt["message"]["delivery"]["delivered_at"]) < deadline,
        "delivered too late: {receipt}"
    );
}

#[test]
fn msg_41_takeover_keeps_a_shell_deadline_behind_a_draft() {
    let home = TestHome::new("recovercommand");
    home.start_named_fake("worker", &[]);
    type_draft(&home, "worker", "mine");
    let sender = send_in_background(&home, &["-w", "-t", "10", "worker", "urgent"]);
    wait_pending(&home, 1);
    let budget = time_to_deliver(&home, 1).unwrap();
    assert!(budget <= secs(10));
    crash(&home);
    assert!(output_within(sender, secs(10)).is_some());
    assert!(
        wait_until(secs(12), || kept(&home, 1).is_none()),
        "MSG-41. A recovered send must expire on its original budget of {budget:?}"
    );
    assert!(home.submitted_messages().is_empty());
}

/// Messages that fill their recipient's waiting input when the daemon crashes do not hold up the
/// next daemon: it serves at once, and its keeper never finds it stalled. What does not fit waits
/// for room, as a send's message does, and no message outlives the deadline it had from its send.
#[test]
fn messages_that_fill_their_recipient_s_input_at_a_crash_do_not_hold_up_the_next_daemon() {
    let home = TestHome::new("restartfull");
    // MSG-41. Raw edits are not replayed. Keep the terminal unavailable to
    // the new daemon too, using the paste mode captured in the screen log.
    let modes = home.folder().join("modes");
    std::fs::write(&modes, b"\x1b[?2004h\x1b[?2004l").unwrap();
    home.start_named_fake(
        "worker",
        &[
            ("FAKECLI_SCREEN_FILE", modes.to_str().unwrap()),
            ("FAKECLI_UNANNOUNCED_PASTE", "1"),
        ],
    );
    type_draft(&home, "worker", "my draft");
    // 40 messages of 8,000 four-byte characters are more than the 1 MiB of input an agent keeps
    // waiting. A connection runs at most 16 calls at once.
    let text = "😀".repeat(8000);
    let mut senders: Vec<DaemonTestClient> = (0..3).map(|_| connect(&home)).collect();
    for n in 0..40 {
        senders[n % 3].send(
            "call",
            json!({ "op": "agent.send", "args": { "to": "worker", "text": text } }),
        );
    }
    assert!(
        wait_until(secs(10), || kept(&home, 40).is_some()),
        "{}",
        home.daemon_log()
    );
    let store = rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    let last: String = store
        .query_row("SELECT max(deadline) FROM messages", [], |row| row.get(0))
        .unwrap();
    let old = home.kill_daemon();
    let crashed = std::time::Instant::now();
    home.wait_for_daemon_after(old, secs(40))
        .expect("the keeper starts the next daemon");
    assert!(
        crashed.elapsed() < secs(10),
        "the next daemon served {:?} after the crash",
        crashed.elapsed()
    );
    // Suspended paste holds the input, so every message is withdrawn by its deadline, nothing of it typed.
    let remaining = || {
        store
            .query_row("SELECT count(*) FROM messages", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
    };
    let by_then = facade_base::time::parse_iso_time(&last).unwrap() + secs(5);
    assert!(
        wait_until(
            by_then
                .duration_since(std::time::SystemTime::now())
                .unwrap_or_default(),
            || remaining() == 0
        ),
        "{} messages were not withdrawn",
        remaining()
    );
    assert!(home.submitted_messages().is_empty());
    assert!(home.screen("worker").contains("my draft"));
    assert!(
        !home.keeper_log().contains("sent no ping"),
        "{}",
        home.keeper_log()
    );
}

fn unconfirmed_paste(receipt: &Value) {
    assert_eq!(
        delivery_of(receipt),
        (
            json!("failure"),
            json!("submission_unconfirmed"),
            json!("unknown"),
            Value::Null
        ),
        "{receipt}"
    );
    assert!(
        receipt["message"]["delivery"]["enter_written"].is_null(),
        "{receipt}"
    );
}

/// MSG-41. The entire message in view could also be a transcript above a person's draft.
#[test]
fn msg_41_a_restart_leaves_the_entire_visible_message_alone() {
    let home = TestHome::new("restartpasted");
    home.start_facade_with(&[("FACADE_TEST_PAUSE_AT", "before-message-enter")]);
    let keys = home.folder().join("keys");
    home.start_named_fake(
        "worker",
        &[
            ("FAKECLI_KEYS", keys.to_str().unwrap()),
            ("FAKECLI_UNFOLD_PASTE", "1"),
        ],
    );
    let send = begin_send(&home, "worker", "hello", Some("r1"));
    crash_at(&home, "before-message-enter");
    drop(send);
    let receipt = repeat_send(&home, "worker", "hello", "r1");
    unconfirmed_paste(&receipt);
    assert!(home.submitted_messages().is_empty());
    assert!(wait_for_screen_text(&home, "worker", "hello"));
    assert_eq!(
        std::fs::read(keys).unwrap(),
        "\x1b[200~📨\x1b[201~\x1b[200~ Message m1 from command line\rhello \x1b[201~".as_bytes(),
    );
    assert!(
        home.daemon_log()
            .contains("a1's CLI may still be inside a paste"),
        "{}",
        home.daemon_log()
    );
}

/// MSG-41. A fold has no continuous copy, even if a previous daemon saved a digest.
#[test]
fn msg_41_a_fold_is_not_a_recovery_proof() {
    let home = TestHome::new("restart-folded");
    home.start_facade_with(&[
        ("FACADE_TEST_PAUSE_AT", "before-message-enter"),
        ("FACADE_TEST_DELIVERY_MS", "6500"),
    ]);
    let keys = home.folder().join("keys");
    home.start_named_fake("worker", &[("FAKECLI_KEYS", keys.to_str().unwrap())]);
    let send = begin_send(&home, "worker", "hello", Some("fold"));
    crash_at(&home, "before-message-enter");
    drop(send);
    let receipt = repeat_send(&home, "worker", "hello", "fold");
    unconfirmed_paste(&receipt);
    assert!(home.submitted_messages().is_empty());
    assert_eq!(
        std::fs::read(keys).unwrap(),
        "\x1b[200~📨\x1b[201~\x1b[200~ Message m1 from command line\rhello \x1b[201~".as_bytes()
    );
}

/// MSG-11, MSG-41. Even a saved digest and the previous heading cannot authorize a key.
#[test]
fn msg_11_41_recovery_leaves_a_draft_with_the_0_0_3_header_alone() {
    let home = TestHome::new("restart-header-0-0-3");
    let programs = home.folder().join("programs");
    install_program(&programs, "grok", &test_binaries().fakecli);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        home.path_with_test_programs()
    );
    let started = home
        .facade_in_an_empty_home()
        .env("PATH", path)
        .env("FAKECLI_LOOK", "grok")
        .args(["start", "-d", "--name", "worker", "grok"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    let worker = home.started_agent(&stdout(&started));
    // The Grok stand-in shows this short paste as literal text.
    assert!(wait_until(LOADED_TIMEOUT, || home
        .inspect_agent(&worker.address)["input"]["state"]
        == "usable"));
    let draft =
        "📨 Message m1 from command line · no reply address: answer in your terminal\nhello ";
    type_raw(
        &mut connect(&home),
        &worker.address,
        &format!("\x1b[200~{draft}\x1b[201~"),
    );
    assert!(wait_for_screen_text(&home, &worker.address, "hello"));
    let send = begin_send(&home, &worker.address, "hello", Some("old-header"));
    wait_pending(&home, 1);
    // Deliberately different from the digest of the visible message.
    let digest = [7u8; 32];
    let store = rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    let marked = store
        .execute(
            "UPDATE messages SET paste = number, paste_header = 3, paste_draft = ?1
             WHERE number = 1 AND paste IS NULL",
            [digest.as_slice()],
        )
        .unwrap();
    assert_eq!(marked, 1);

    crash(&home);
    drop(send);
    let receipt = repeat_send(&home, &worker.address, "hello", "old-header");
    unconfirmed_paste(&receipt);
    assert!(home.submitted_messages().is_empty());
    assert!(wait_for_screen_text(&home, &worker.address, "hello"));
}

/// MSG-41. The first paste stays put. The second message keeps its place and its deadline.
#[test]
fn msg_41_only_the_unstarted_message_is_typed_after_a_crash() {
    recovered_pair(true);
}

#[test]
fn msg_41_clearing_both_pastes_is_not_a_return_to_the_second_pastes_start() {
    recovered_pair(false);
}

fn recovered_pair(reports: bool) {
    let home = TestHome::new("restartorder");
    // Leave ample time for a loaded host in the native-report case. Without reports we
    // also exercise the normal deadline when the CLI clears both pastes together.
    let mut settings = vec![("FACADE_TEST_PAUSE_AT", "before-message-enter")];
    let mut env = vec![("FAKECLI_UNFOLD_PASTE", "1")];
    if reports {
        settings.push(("FACADE_TEST_DELIVERY_MS", "120000"));
        env.push(("FAKECLI_STATUS", "1"));
    }
    home.start_facade_with(&settings);
    let worker = home.start_named_fake("worker", &env);
    // MSG-41. Keep the entire first message visible, including its unique heading.
    let mut wire = connect(&home);
    let watch = wire.request(
        "watch",
        json!({"topic":"attach", "args":{"target":worker.id}}),
    );
    wire.call_ok(
        "attach.resize",
        json!({
            "watch":watch["result"]["watch"], "size":{"cols":232,"rows":90}
        }),
    );
    type_draft(&home, "worker", "my draft");
    // Two messages too long to go in one paste of 32 KiB: the first is pasted alone, and the second
    // waits behind it.
    let (long, short) = ("😀".repeat(8000), "😀".repeat(300));
    let first = begin_send(&home, "worker", &long, Some("r1"));
    wait_pending(&home, 1);
    let second = begin_send(&home, "worker", &short, Some("r2"));
    wait_pending(&home, 2);
    home.erase_typed("worker", "my draft");
    crash_at(&home, "before-message-enter");
    drop((first, second));
    unconfirmed_paste(&repeat_send(&home, "worker", &long, "r1"));
    let receipt = repeat_send(&home, "worker", &short, "r2");
    if reports {
        assert_eq!(delivery_of(&receipt), typed_in(), "{receipt}");
    } else {
        // MSG-35. The old paste filled the input before the second write. An empty
        // input is a different frame, so the daemon lacks positive confirmation.
        assert_eq!(
            delivery_of(&receipt),
            (
                json!("failure"),
                json!("submission_unconfirmed"),
                json!("full"),
                Value::Null
            ),
            "{receipt}"
        );
        assert_eq!(receipt["message"]["delivery"]["enter_written"], true);
    }
    assert_eq!(
        home.submitted_messages(),
        [format!(
            "📨 Message m1 from command line\n{long} 📨 Message m2 from command line\n{short} "
        )],
        "the next paste follows the untouched first paste, each exactly once"
    );
}

/// MSG-34, MSG-35, MSG-39. After a confirmed clear, both a short message and a
/// clipped paste with consecutive new tail rows can be submitted. Verify the actual
/// contents and the write stream, including every copy of a repeated character.
#[test]
fn a_guarded_paste_with_a_visible_tail_reaches_the_cli_once() {
    let home = TestHome::new("guarded-clipped-paste");
    home.start_facade_with(&[("FACADE_TEST_DELIVERY_MS", "8000")]);
    let keys = home.folder().join("keys");
    home.start_named_fake(
        "worker",
        &[
            ("FAKECLI_UNFOLD_PASTE", "1"),
            ("FAKECLI_KEYS", keys.to_str().unwrap()),
        ],
    );

    let send_after_clear = |number, text: &str| {
        type_draft(&home, "worker", "my draft");
        let send = begin_send(&home, "worker", text, None);
        wait_pending(&home, number);
        home.run_facade_ok(&["type", "worker", "--key", "Ctrl+C"]);
        send.receipt()
    };

    let short = send_after_clear(1, "first line\nsecond line");
    assert_eq!(delivery_of(&short), typed_in(), "{short}");
    let submitted = "📨 Message m1 from command line\nfirst line\nsecond line ";
    assert_eq!(home.submitted_messages(), [submitted]);

    let long = "😀".repeat(8000);
    let receipt = send_after_clear(2, &long);
    assert_eq!(delivery_of(&receipt), typed_in(), "{receipt}");
    assert_eq!(receipt["message"]["delivery"]["enter_written"], true);
    let second = format!("📨 Message m2 from command line\n{long} ");
    assert_eq!(home.submitted_messages(), [submitted, second.as_str()]);
    let written = std::fs::read(keys).unwrap();
    let paste =
        format!("\x1b[200~📨\x1b[201~\x1b[200~ Message m2 from command line\r{long} \x1b[201~\r");
    assert!(written.ends_with(paste.as_bytes()), "{:?}", written.last());
    // Two drafts typed as keys, then one symbol and one body for each of the two sends.
    let stream = String::from_utf8(written).unwrap();
    assert_eq!(stream.matches("my draft").count(), 2);
    assert_eq!(stream.matches("\x1b[200~📨\x1b[201~").count(), 2);
    assert_eq!(stream.matches("\x1b[200~ Message m").count(), 2);
    assert_eq!(stream.matches("\x1b[200~").count(), 4);
}

/// MSG-41. A recorded paste is unconfirmed even if no bytes reached the terminal.
/// The original message cannot be taken a second time by reading the inbox.
#[test]
fn a_paste_recorded_but_not_written_when_its_daemon_crashes_is_never_typed() {
    let home = TestHome::new("restartrecorded");
    home.start_facade_with(&[("FACADE_TEST_PAUSE_AT", "after-paste-commit")]);
    let worker = home.start_named_fake("worker", &[]);
    let send = begin_send(&home, "worker", "hello", Some("r1"));
    crash_at(&home, "after-paste-commit");
    drop(send);
    let receipt = repeat_send(&home, "worker", "hello", "r1");
    assert_eq!(
        delivery_of(&receipt),
        (
            json!("failure"),
            json!("submission_unconfirmed"),
            json!("unknown"),
            Value::Null
        ),
        "{receipt}"
    );
    assert!(home.submitted_messages().is_empty(), "never typed");
    assert!(
        !home.screen("worker").contains("hello"),
        "{}",
        home.screen("worker")
    );
    assert!(
        read_messages(&mut tools_of(&home, &worker.id), json!({})).is_empty(),
        "a read takes only what has not begun to be typed"
    );
}

/// A read stopped between its record and its answer when its daemon crashes delivered the message:
/// the next daemon never types it, and the next message goes in alone once the draft holding the
/// input clears.
#[test]
fn a_message_read_when_its_daemon_crashes_is_never_typed_by_the_next() {
    let home = TestHome::new("restartread");
    home.start_facade_with(&[("FACADE_TEST_PAUSE_AT", "after-read-commit")]);
    let worker = home.start_named_fake("worker", &[]);
    type_draft(&home, "worker", "my draft");
    let send = begin_send(&home, "worker", "read me", Some("r1"));
    wait_pending(&home, 1);
    // Keep the read on the connection that is about to die. The relay program would reopen an
    // unanswered read on the next daemon.
    let mut reader = McpTestClient::relay_configured(&home, &worker.id);
    reader.send(
        "tools/call",
        json!({ "name": "read_messages", "arguments": {} }),
    );
    crash_at(&home, "after-read-commit");
    drop((send, reader));
    let receipt = repeat_send(&home, "worker", "read me", "r1");
    assert_eq!(
        delivery_of(&receipt).3,
        "read",
        "the read delivered it before it answered: {receipt}"
    );
    home.release_recovered_draft("worker", "my draft");
    assert_eq!(
        home.run_facade_ok(&["send", "worker", "next", "-w"]).trim(),
        delivered(&home, &worker.id, "m2")
    );
    assert_eq!(
        home.submitted_messages(),
        ["📨 Message m2 from command line\nnext "],
        "the read message is never typed"
    );
}

#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses the debug hold on message submission"
)]
fn an_expired_paste_stays_in_the_input_through_a_daemon_restart() {
    let home = TestHome::new("restart-late-withdrawal");
    home.start_facade_with(&[("FACADE_TEST_DELIVERY_MS", "8000")]);
    home.fault("hold-message-enter", "");
    let keys = home.folder().join("keys");
    let worker = home.start_named_fake("worker", &[("FAKECLI_KEYS", keys.to_str().unwrap())]);
    let text = "a full paste that expires before submission";
    let request = "withdraw-after-restart";
    let send = begin_send(&home, "worker", text, Some(request));
    let store = rusqlite::Connection::open_with_flags(
        home.path.join("framework/facade.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    assert!(wait_for_screen_text(
        &home,
        &worker.address,
        "[Pasted text #1 +1 lines]"
    ));
    assert!(store.query_row(
        "SELECT paste_draft IS NULL FROM messages WHERE number = 1 AND paste = 1 AND status = 'pending'",
        [], |row| row.get::<_, bool>(0)
    ).unwrap());
    let screen = home.screen(&worker.address);
    assert!(screen.contains("[Pasted text #1 +1 lines]"), "{screen}");
    let pasted = std::fs::read(&keys).unwrap();
    assert!(
        pasted
            .windows(text.len())
            .any(|bytes| bytes == text.as_bytes())
    );
    assert!(pasted.ends_with(b"\x1b[201~"));

    let original = send.receipt();
    assert_eq!(original["id"], receipt_id(&home, &worker.id, "m1"));
    assert_eq!(
        delivery_of(&original),
        (
            json!("failure"),
            json!("submission_unconfirmed"),
            json!("full"),
            Value::Null,
        )
    );
    assert_eq!(original["message"]["delivery"]["enter_written"], false);

    let old = home.kill_daemon();
    home.wait_for_daemon_after(old, LOADED_TIMEOUT)
        .expect("the keeper starts a replacement for the same CLI");
    let retry = repeat_send(&home, "worker", text, request);
    assert_eq!(retry["id"], original["id"], "{retry}");
    assert_eq!(
        retry["message"]["delivery"], original["message"]["delivery"],
        "{retry}"
    );
    assert_ne!(retry["withdrawn"], true, "{retry}");
    assert_eq!(std::fs::read(&keys).unwrap(), pasted, "no key follows");
    let screen = home.screen(&worker.address);
    assert!(screen.contains("[Pasted text #1 +1 lines]"), "{screen}");
    assert!(home.submitted_messages().is_empty());
    type_raw(&mut connect(&home), &worker.address, "\x03");

    std::fs::remove_file(home.path.join("framework/hold-message-enter")).unwrap();
    assert_eq!(
        home.run_facade_ok(&["send", "worker", "next message", "-w"])
            .trim(),
        delivered(&home, &worker.id, "m2")
    );
    assert_eq!(
        home.submitted_messages(),
        ["📨 Message m2 from command line\nnext message "],
    );
}

#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the test pause of debug builds")]
fn the_relay_reports_the_interrupted_read_and_leaves_the_rest_unread() {
    let home = TestHome::new("relay-restart-read");
    home.start_facade_with(&[("FACADE_TEST_PAUSE_AT", "after-read-commit")]);
    let worker = home.start_named_fake("worker", &[]);
    type_draft(&home, "worker", "my draft");
    let old_send = begin_send(&home, "worker", "committed before interruption", Some("r1"));
    wait_pending(&home, 1);
    let mut relay = McpTestClient::open_configured(&home, &worker.id);
    let id = relay.send(
        "tools/call",
        json!({"name": "read_messages", "arguments": {}}),
    );
    crash_at(&home, "after-read-commit");
    drop(old_send);
    let interrupted = relay.tool_answer(id);
    assert_eq!(interrupted["reason"], "unavailable", "{interrupted}");
    assert!(
        interrupted["message"]
            .as_str()
            .unwrap()
            .contains("Use read_messages with last")
    );
    let history = read_messages(&mut relay, json!({"last": 1}));
    assert_eq!(history[0]["text"], "committed before interruption");
    // MSG-41. The saved flag survives even though the read already committed. The next
    // message's symbol finds the draft and the message waits.
    assert!(wait_until(secs(10), || home
        .screen("worker")
        .contains("my draft")));
    let next_send = begin_send(&home, "worker", "unread after interruption", Some("r2"));
    wait_pending(&home, 2);
    let unread = read_messages(&mut relay, json!({}));
    assert_eq!(unread.len(), 1, "{unread:?}");
    assert_eq!(unread[0]["text"], "unread after interruption");
    drop(next_send);
}

/// A message whose recipient ended while no daemon ran fails as ended in the next daemon. The
/// keeper, holding no CLI once the recipient ended, exits with the daemon; the next command starts
/// Facade Framework again, and the agent is ended there, its terminal closed.
#[test]
fn a_message_whose_recipient_ended_while_no_daemon_ran_fails_as_ended() {
    let home = TestHome::new("restartended");
    let worker = home.start_named_fake("worker", &[]);
    type_draft(&home, "worker", "my draft");
    let send = begin_send(&home, "worker", "hello", Some("r1"));
    wait_pending(&home, 1);
    let (daemon, _) = home.lock_record("daemon").unwrap();
    pause_process(daemon);
    kill_process(worker.pid);
    kill_process(daemon);
    drop(send);
    let receipt = repeat_send(&home, "worker", "hello", "r1");
    assert_eq!(
        delivery_of(&receipt),
        (json!("failure"), json!("ended"), json!("none"), Value::Null),
        "{receipt}"
    );
}

/// Removing an agent deletes its inbox and keeps what it sent in its recipients' inboxes, across a
/// restart too.
#[test]
fn a_removed_agent_s_inbox_goes_and_what_it_sent_stays() {
    let home = TestHome::new("removedinbox");
    let worker = home.start_named_fake("worker", &[]);
    let other = home.start_named_fake("other", &[]);
    let worker_address = address(&home, &worker.id);
    assert_eq!(
        home.run_facade_ok(&["send", "worker", "to worker", "-w"])
            .trim(),
        delivered(&home, &worker.id, "m1")
    );
    let sent = tools_of(&home, &worker.id).call(
        "send_message",
        json!({ "to": "other", "text": "from worker" }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    assert!(wait_for_screen_text(&home, &other.id, "from worker"));
    home.wait_for_terminal_delivery(2);
    home.remove_agent("worker");
    // The removed agent has no tools left to read its inbox with: the store shows it is gone.
    assert!(kept(&home, 1).is_none() && kept(&home, 2).is_some());
    crash(&home);
    let all = read_messages(&mut tools_of(&home, &other.id), json!({ "last": 10 }));
    assert_eq!(
        (&all[0]["id"], &all[0]["from"], all.len()),
        (&json!("m2"), &json!(worker_address), 1),
        "{all:?}"
    );
    assert!(kept(&home, 1).is_none());
}

/// Messages kept for 30 days are deleted as a daemon starts, with the long-read files that hold
/// them; newer ones and their files stay, across an idle exit, and numbers go on.
#[test]
fn life_46_store_12_messages_older_than_30_days_go_with_their_files_as_a_daemon_starts() {
    let home = TestHome::new("expiry");
    connect(&home);
    home.wait_for_idle_exit();
    let month_ago = facade_base::time::iso_time(
        std::time::SystemTime::now() - std::time::Duration::from_secs(31 * 24 * 60 * 60),
    );
    let connection = rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    for (number, at) in [(1, month_ago.as_str()), (2, &facade_base::time::iso_now())] {
        connection
            .execute(
                "INSERT INTO messages (number, \"from\", \"to\", text, at, status, text_written, \
                 enter_written, delivered_via, delivered_at)
				 VALUES (?1, 'human', 'a9', 'hi', ?2, 'success', 'full', 1, 'terminal', ?2)",
                rusqlite::params![number, at],
            )
            .unwrap();
    }
    connection
        .execute("UPDATE message_numbers SET next = 3", [])
        .unwrap();
    drop(connection);
    let results = home.path.join("framework/results");
    facade_base::files::create_private_folder_all(&results).unwrap();
    for name in [
        "messages-m1-20261011T000000000Z-1-0.txt",
        "messages-m2-20261111T000000000Z-1-1.txt",
    ] {
        std::fs::write(results.join(name), "x").unwrap();
    }
    connect(&home);
    assert!(
        kept(&home, 1).is_none() && kept(&home, 2).is_some(),
        "the message from 31 days ago went"
    );
    let left: Vec<String> = std::fs::read_dir(&results)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["messages-m2-20261111T000000000Z-1-1.txt"]);
    let next: i64 = rusqlite::Connection::open(home.path.join("framework/facade.db"))
        .unwrap()
        .query_row("SELECT next FROM message_numbers", [], |row| row.get(0))
        .unwrap();
    assert_eq!(next, 3, "numbers go on");
}

/// A message whose recipient is not listed after a restart, as an agent whose record this build
/// cannot read, waits for a read until its deadline, then is withdrawn with nothing typed.
#[test]
fn a_message_whose_recipient_is_not_listed_after_a_restart_fails_at_its_deadline() {
    let home = TestHome::new("restartunlisted");
    home.start_named_fake("worker", &[]);
    type_draft(&home, "worker", "my draft");
    let send = begin_send(&home, "worker", "hello", None);
    wait_pending(&home, 1);
    let store = rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    store
        .execute(
            "UPDATE agents SET pid = 'unreadable' WHERE agent_id = 'a1'",
            [],
        )
        .unwrap();
    crash(&home);
    drop(send);
    assert!(
        home.agents().is_empty(),
        "an agent whose record this build cannot read is not listed"
    );
    // Nothing lists the recipient, so no read or receipt shows the message: the store does.
    assert!(
        wait_until(secs(40), || kept(&home, 1).is_none()),
        "{:?}",
        kept(&home, 1)
    );
    assert!(home.submitted_messages().is_empty());
}

/// MSG-29, MSG-41. Save a change to the draft while the daemon is running. A crash runs no
/// shutdown handler. The saved flag leaves the line uncertain, so the next symbol checks it, finds
/// the draft and is taken back. A second crash must not revive a released hold.
#[test]
fn msg_41_a_draft_kept_across_a_crash_holds_the_next_message() {
    let home = TestHome::new("heldedit");
    home.start_named_fake("worker", &[]);
    type_draft(&home, "worker", "kept");
    let state = || home.inspect_agent("worker")["input"]["state"].clone();
    assert!(wait_until(secs(10), || state() == "draft"));
    crash(&home);
    assert!(wait_until(secs(10), || state() == "usable"));
    let sent = home.run_facade(&["send", "worker", "blocked", "-w", "-t", "5"]);
    assert_eq!(sent.status.code(), Some(1));
    assert!(
        stderr(&sent).contains("Its terminal has an unfinished draft."),
        "{}",
        stderr(&sent)
    );
    let screen = home.screen("worker");
    assert!(screen.contains("kept"), "{screen}");
    assert!(!screen.contains("📨"), "{screen}");
    assert!(home.submitted_messages().is_empty());
    for _ in "kept".chars() {
        home.run_facade_ok(&["type", "worker", "--key", "Backspace"]);
    }
    assert!(wait_until(secs(10), || !home
        .screen("worker")
        .contains("kept")));
    home.run_facade_ok(&["type", "worker", "--key", "Enter"]);
    assert!(wait_until(secs(10), || state() == "usable"));
    crash(&home);
    home.run_facade_ok(&["send", "worker", "next", "-w"]);
    assert_eq!(
        home.submitted_messages(),
        ["📨 Message m2 from command line\nnext "]
    );
}
