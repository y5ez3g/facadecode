//! Scenarios for `facade send`, `facade rename` and delivery receipts. Even inside an agent's
//! terminal, `facade send` identifies the sender as the command line.
//!
//! The typist protects the person's draft and skips a waiting message if the agent has already read
//! it. The typist never types a space or presses Backspace to check for a hint in the input box
//! (MSG-29, MSG-31, MSG-33, MSG-39).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use facade_scenarios::messages::*;
use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

/// Runs `facade` as a command in agent `agent`'s terminal does, with the agent's `FACADE_AGENT`:
/// it still acts as the command line.
fn facade_as(home: &TestHome, agent: &str, args: &[&str]) -> Output {
    home.command(&test_binaries().facade)
        .env("FACADE_AGENT", agent)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("could not run facade")
}

/// MSG-8: The Shell gets a failed delivery for a saved message to a program with no input rule.
#[test]
fn msg_8_a_shell_send_to_a_custom_program_is_saved_and_fails_as_unsupported() {
    let home = TestHome::new("sendcustom");
    let keys = home.folder().join("keys");
    let program = home.start_as("custom", &[("FAKECLI_KEYS", keys.to_str().unwrap())]);
    let text = "for the custom program";
    let sent = home.run_facade(&["send", &program.address, text, "-w"]);
    assert!(!sent.status.success(), "{sent:?}");

    let db = rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    let saved: String = db
        .query_row(
            r#"SELECT text FROM messages WHERE number = 1 AND "to" = ?1"#,
            [&program.id],
            |row| row.get(0),
        )
        .unwrap_or_else(|error| panic!("{error}: {sent:?}"));
    assert_eq!(saved, text);
    assert_eq!(
        kept(&home, 1),
        Some((
            "failure".into(),
            Some("unsupported".into()),
            "none".into(),
            None,
            None
        )),
        "{sent:?}"
    );
    // A marker makes the CLI read any earlier input before we check its log.
    type_draft(&home, &program.address, "marker");
    assert_eq!(std::fs::read(keys).unwrap(), b"marker");
}

/// MSG-12: A notice in the sender's own inbox cannot serve as the original, even with a live target.
#[test]
fn msg_12_a_reply_to_a_notice_is_refused_without_saving_or_typing_it() {
    let home = TestHome::new("replynotice");
    let creator = home.start_named_fake("creator", &[]);
    let keys = home.folder().join("keys");
    let other = home.start_named_fake("other", &[("FAKECLI_KEYS", keys.to_str().unwrap())]);
    let mut tools = tools_of(&home, &creator.id);
    let child = tools.call(
        "start_agent",
        json!({"name": "child", "cli": "fake", "folder": home.project}),
    );
    assert_eq!(child["status"], "success", "{child}");
    let stopped =
        tools_of(&home, &other.id).call("stop_agent", json!({"agent": child["data"]["id"]}));
    assert_eq!(stopped["status"], "success", "{stopped}");

    let mut inbox = Vec::new();
    assert!(
        wait_until(secs(30), || {
            inbox = read_messages(&mut tools, json!({"last": 1}));
            inbox.first().is_some_and(|row| row["from"] == "facade")
        }),
        "creator inbox: {inbox:?}, child: {child}"
    );
    let text = "answer to the notice";
    let refused = tools.call(
        "send_message",
        json!({
            "to": other.address, "text": text, "reply_to": inbox[0]["id"]
        }),
    );
    assert_eq!(refused["status"], "failure", "{refused}");
    assert_eq!(refused["reason"], "invalid_argument", "{refused}");
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("notice and cannot receive replies"),
        "{refused}"
    );

    let db = rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    let saved: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM messages WHERE text = ?1",
            [text],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(saved, 0, "{refused}");
    type_draft(&home, &other.address, "marker");
    assert_eq!(std::fs::read(keys).unwrap(), b"marker");
}

/// MSG-11, MCP-17: A message is pasted as one draft with its sender, number and reply reference.
/// A managed relay replies using its inbox number. The sender still gets the full receipt address.
#[test]
fn msg_7_11_12_a_message_is_typed_into_its_recipient_s_input_under_a_header_naming_its_sender() {
    let home = TestHome::new("send");
    let ada = home.start_named_fake("ada", &[]);
    let bob = home.start_named_fake("bob", &[]);
    let hello = home.hello_result().unwrap();
    home.run_facade_ok(&[
        "machine",
        "rename",
        hello["machine_id"].as_str().unwrap(),
        "laptop",
    ]);
    let mut ada_relay = McpTestClient::open_configured(&home, &ada.id);
    let mut bob_relay = McpTestClient::open_configured(&home, &bob.id);
    let ada_address = format!("{}@laptop", ada.id);
    let bob_address = format!("{}@laptop", bob.id);

    let from_command = facade_as(
        &home,
        "a9",
        &["send", "ada", "hi from the command line", "-w"],
    );
    assert!(from_command.status.success(), "{}", stderr(&from_command));
    assert_eq!(
        stdout(&from_command).trim(),
        delivered(&home, &ada.id, "m1")
    );
    let sent = bob_relay.call(
        "send_message",
        json!({ "to": ada_address, "text": "hi ada" }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    assert_eq!(sent["data"]["id"], "m2@laptop", "{sent}");
    assert!(wait_for_screen_text(&home, &ada_address, "hi ada"));
    let mut inbox = Value::Null;
    assert!(
        wait_until(secs(10), || {
            inbox = ada_relay.call("read_messages", json!({ "last": 1 }));
            inbox["data"]["messages"][0]["id"] == "m2"
        }),
        "{inbox}"
    );
    assert_eq!(inbox["status"], "success", "{inbox}");
    let original = &inbox["data"]["messages"][0];
    assert_eq!(original["id"], "m2", "{inbox}");
    assert_eq!(original["from"], bob_address, "{inbox}");
    assert_eq!(original["text"], "hi ada", "{inbox}");
    let reply = ada_relay.call(
        "send_message",
        json!({
            "to": original["from"], "text": "hi bob\nsecond line", "reply_to": original["id"],
        }),
    );
    assert_eq!(reply["status"], "success", "{reply}");
    assert_eq!(reply["data"]["id"], "m3@laptop", "{reply}");
    assert!(wait_for_screen_text(&home, &bob.id, "second line"));
    assert_eq!(
        home.submitted_messages(),
        [
            "📨 Message m1 from command line\nhi from the command line ".to_owned(),
            format!("📨 Message m2 from bob ({bob_address})\nhi ada "),
            format!(
                "📨 Message m3 from ada ({ada_address}) · in reply to m2\nhi bob\nsecond line "
            ),
        ]
    );
    let screen = home.screen("bob");
    assert!(
        screen.contains(&format!(
            "> 📨 Message m3 from ada ({ada_address}) · in reply to m2"
        )) && screen.contains("\n  hi bob\n  second line"),
        "the test CLI shows every line: {screen}"
    );
    home.wait_for_terminal_delivery(3);
    let read = bob_relay.call("read_messages", json!({ "last": 1 }));
    assert_eq!(read["status"], "success", "{read}");
    let shown = &read["data"]["messages"][0];
    assert_eq!(shown["id"], "m3", "{read}");
    assert_eq!(shown["reply_to"], "m2", "{read}");

    let mut wire = connect(&home);
    let refused = wire.call(
        "agent.send",
        json!({ "to": bob_address, "text": "x", "reply_to": "m2" }),
    );
    assert_eq!(error_reason(&refused), "invalid_argument", "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("The command line has no inbox"),
        "{refused}"
    );
    let refused = ada_relay.call(
        "send_message",
        json!({ "to": bob_address, "text": "x", "reply_to": "m1" }),
    );
    assert_eq!(refused["status"], "failure", "{refused}");
    assert_eq!(refused["reason"], "invalid_argument", "{refused}");
    assert!(
        refused["message"].as_str().unwrap().contains(
            "The original command-line message has no reply address; reply in your terminal"
        ),
        "{refused}"
    );

    let refused = |output: Output| {
        assert!(!output.status.success(), "{}", stdout(&output));
        stderr(&output)
    };
    assert!(
        refused(home.run_facade(&["send", "ada", " \t"])).contains("Message text cannot be blank.")
    );
    assert!(
        refused(home.run_facade(&["send", "ada", "a\u{7}b"])).contains("control character U+0007")
    );
    for missing in ["nobody", "#human", "#HUMAN", "human", "@Human"] {
        let failure = wire.call("agent.send", json!({ "to": missing, "text": "x" }));
        assert_eq!(error_reason(&failure), "not_found", "{failure}");
        assert_eq!(
            failure["error"]["message"],
            format!("No agent or guest matches {missing:?}.")
        );
    }
    home.run_facade_ok(&["stop", &bob_address]);
    home.wait_for_agent_end("bob");
    for target in [bob.id.as_str(), bob_address.as_str(), "bob"] {
        let failure = wire.call("agent.send", json!({ "to": target, "text": "x" }));
        assert_eq!(error_reason(&failure), "ended", "{failure}");
        assert!(
            failure["error"]["message"]
                .as_str()
                .unwrap()
                .contains(&bob_address),
            "{failure}"
        );
    }
    assert_eq!(
        home.submitted_messages().len(),
        3,
        "a refused message is never typed"
    );
    home.run_facade_ok(&["rename", &ada_address, "human"]);
    assert_eq!(
        home.run_facade_ok(&["send", "human", "an Agent named human", "-w"])
            .trim(),
        delivered(&home, &ada.id, "m4")
    );
    assert!(wait_for_screen_text(&home, &ada.id, "an Agent named human"));
}

/// A sender's name shows on its message's header line whatever it holds, so the recipient's CLI
/// takes the message whole, once.
#[test]
fn a_sender_s_name_cannot_break_out_of_its_message_s_header() {
    let home = TestHome::new("sendname");
    let evil = home.start_named_fake("evil\u{1b}[201~\rINJECTED", &[]);
    home.start_named_fake("bob", &[]);
    let sent = tools_of(&home, &evil.id).call("send_message", json!({ "to": "bob", "text": "hi" }));
    assert_eq!(sent["status"], "success", "{sent}");
    assert!(wait_for_screen_text(&home, "bob", "hi"));
    let address = address(&home, &evil.id);
    assert_eq!(
        home.submitted_messages(),
        [format!(
            "📨 Message m1 from evil [201~ INJECTED ({address})\nhi "
        )]
    );
    let listed = home.run_facade_ok(&["list"]);
    assert!(
        !listed.contains('\u{1b}') && !listed.contains('\r') && listed.lines().count() == 3,
        "{listed:?}"
    );
}

/// A CLI that keeps the paste after Enter has taken no message. The receipt still records that
/// the text and Enter reached its terminal.
#[test]
fn dapi_24_a_send_fails_when_its_cli_keeps_the_draft_after_enter() {
    let home = TestHome::new("kept-after-enter");
    home.start_facade_with(&[("FACADE_TEST_DELIVERY_MS", "5000")]);
    home.start_named_fake("worker", &[("FAKECLI_IGNORE_ENTER", "1")]);
    let receipt = begin_send(&home, "worker", "still in the input", None).receipt();
    let delivery = &receipt["message"]["delivery"];
    assert_eq!(delivery["status"], "failure", "{receipt}");
    assert_eq!(delivery["reason"], "submission_unconfirmed", "{receipt}");
    assert_eq!(delivery["text_written"], "full", "{receipt}");
    assert_eq!(delivery["enter_written"], true, "{receipt}");
    assert!(home.submitted_messages().is_empty());
}

/// The first Enter is lost, and the first message stays in the input. Returns the bytes that a
/// second message types until its deadline, where it fails because of a draft.
fn typed_after_an_unconfirmed_message(case: &str, look: &[(&str, &str)]) -> Vec<u8> {
    let home = TestHome::new(case);
    // Both messages are expected to fail at their deadlines. On a busy machine, it can take
    // several seconds for the test CLI to draw the first message and for the daemon to press Enter.
    home.start_facade_with(&[("FACADE_TEST_DELIVERY_MS", "8000")]);
    let keys = home.folder().join("keys");
    let mut env = vec![
        ("FAKECLI_IGNORE_FIRST_ENTER", "1"),
        ("FAKECLI_KEYS", keys.to_str().unwrap()),
    ];
    env.extend(look);
    home.start_named_fake("worker", &env);
    if case == "starting" {
        assert!(wait_for_screen_text(&home, "worker", "Starting session"));
    }
    // A receipt can arrive before the test CLI records a key it was sent.
    let recorded_through = |last: &[u8]| {
        let mut recorded = Vec::new();
        let ended = wait_until(LOADED_TIMEOUT, || {
            recorded = std::fs::read(&keys).unwrap();
            recorded.ends_with(last)
        });
        assert!(ended, "{case}: {recorded:?}");
        recorded
    };
    let receipt = begin_send(&home, "worker", "first text", None).receipt();
    let delivery = &receipt["message"]["delivery"];
    assert_eq!(delivery["status"], "failure", "{case}: {receipt}");
    assert_eq!(delivery["reason"], "submission_unconfirmed");
    assert_eq!(delivery["text_written"], "full");
    assert_eq!(delivery["enter_written"], true);
    assert!(home.submitted_messages().is_empty());
    let first = recorded_through(b"\x1b[201~\r");

    let second = begin_send(&home, "worker", "second text", None).receipt();
    let delivery = &second["message"]["delivery"];
    assert_eq!(delivery["status"], "failure", "{case}: {second}");
    assert_eq!(delivery["reason"], "input_draft", "{case}: {second}");
    assert_eq!(delivery["text_written"], "none", "{case}: {second}");
    // By the time the test CLI records `#`, it has recorded all the keys sent before it.
    type_raw(&mut connect(&home), "worker", "#");
    let typed = recorded_through(b"#");
    assert!(home.submitted_messages().is_empty(), "{case}");
    typed[first.len()..typed.len() - 1].to_vec()
}

/// MSG-29, MSG-33, MSG-37. The first Enter is lost, and the first message stays in the input.
/// The second message's symbol finds it and is taken back: the two never go together.
#[test]
fn a_later_send_never_joins_an_unconfirmed_message() {
    let printing = [("FAKECLI_PRINT_MS", "80"), ("FAKECLI_UNFOLD_PASTE", "1")];
    std::thread::scope(|scope| {
        for (case, look) in [("idle", &[][..]), ("printing", &printing)] {
            scope.spawn(move || {
                let typed = typed_after_an_unconfirmed_message(case, look);
                let symbols = typed.windows(4).filter(|w| *w == "📨".as_bytes()).count();
                assert_eq!(symbols, 1, "{case}: {typed:?}");
                assert!(typed.ends_with(b"\x7f"), "{case}: {typed:?}");
                assert!(!typed.contains(&b'\r'), "{case}: {typed:?}");
            });
        }
    });
}

/// MSG-29, MSG-33. Grok Build draws its box's left border on every row. While an unconfirmed
/// message stays in such a box, the next one types nothing and fails as `input_draft` at its
/// deadline.
#[test]
fn msg_29_a_later_send_types_nothing_into_a_bordered_box_with_an_unconfirmed_message() {
    let grok = [("FAKECLI_LOOK", "grok"), ("FAKECLI_GROK_START_MS", "16000")];
    let typed = typed_after_an_unconfirmed_message("starting", &grok);
    assert!(typed.is_empty(), "{typed:?}");
}

/// A message a draft holds until its deadline fails, and its send says the draft held it.
#[test]
fn a_send_a_draft_held_until_its_deadline_says_so() {
    let home = TestHome::new("sendheld");
    let worker = home.start_named_fake("worker", &[]);
    type_draft(&home, "worker", "my draft");
    let sent = home.run_facade(&["send", "worker", "hello", "-w"]);
    assert_eq!(sent.status.code(), Some(1));
    let said = stderr(&sent);
    assert!(
        said.starts_with(&format!(
            "Error: Could not deliver {} to worker ({}). ",
            receipt_id(&home, &worker.id, "m1"),
            worker.address
        )) && said.contains("Its terminal has an unfinished draft.")
            && !said.contains("(failed)"),
        "{said}"
    );
    assert!(home.submitted_messages().is_empty());
}

/// DAPI-26, SHELL-17: the time between reading a Terminal call and admitting it spends its
/// delivery budget, leaving time for the held-draft receipt to reach the Shell.
#[test]
fn dapi_26_a_local_send_uses_its_budget_while_waiting_for_admission() {
    let home = TestHome::new("send-admission");
    let gate = "before-send-admission";
    home.start_facade_with(&[("FACADE_TEST_GATES", gate)]);
    home.start_named_fake("worker", &[]);
    type_draft(&home, "worker", "my draft");

    let sending = send_in_background(&home, &["worker", "hello", "-w", "-t", "10"]);
    home.wait_for_gate(gate);
    // Spend more than the 750 ms reserved for settlement and the receipt.
    std::thread::sleep(std::time::Duration::from_millis(1_250));
    home.release_gate(gate);

    let sent = output_within(sending, LOADED_TIMEOUT).expect("the Shell answers within its budget");
    let said = stderr(&sent);
    assert_eq!(sent.status.code(), Some(1), "{said}");
    assert!(
        said.contains("Its terminal has an unfinished draft."),
        "{said}"
    );
    assert!(home.submitted_messages().is_empty());
}

/// The typist never types a message over a draft: the message waits until the input is empty, then
/// goes in alone.
#[test]
fn dapi_24_a_message_waits_while_a_draft_holds_the_input_and_never_types_over_it() {
    let home = TestHome::new("senddraft");
    home.start_named_fake("worker", &[]);
    type_draft(&home, "worker", "my draft");
    let send = begin_send(&home, "worker", "hello", None);
    wait_pending(&home, 1);
    // The person clears the draft; keys go before a message waiting for the input.
    home.erase_typed("worker", "my draft");
    let receipt = send.receipt();
    assert_eq!(receipt["message"]["message_id"], "m1", "{receipt}");
    assert_eq!(delivery_of(&receipt), typed_in(), "{receipt}");
    assert_eq!(
        receipt["message"]["delivery"]["enter_written"], true,
        "{receipt}"
    );
    assert_eq!(
        home.submitted_messages(),
        ["📨 Message m1 from command line\nhello "],
        "the draft was never typed over"
    );
}

/// A CLI redraws frame after frame while messages go in. Each draw queries its terminal's device
/// attributes, and each reply triggers the next redraw. The CLI redraws more often than once every
/// 200 ms, and a read can end before the CLI draws the input box (MSG-33).
#[test]
fn messages_go_into_a_cli_that_redraws_without_a_pause() {
    const ATTRIBUTES_REPLY: &[u8] = b"\x1b[?6c";
    const PASTE_END: &[u8] = b"\x1b[201~";

    for sync in ["0", "1"] {
        let home = TestHome::new("busyredraw");
        let keys = home.folder().join("keys");
        let key_times = home.folder().join("key-times");
        std::fs::write(&keys, []).unwrap();
        let worker = home.start_fake_with(
            "worker",
            &[
                ("FAKECLI_NAME", "worker\u{1b}[c"),
                ("FAKECLI_SYNC", sync),
                ("FAKECLI_KEYS", keys.to_str().unwrap()),
                ("FAKECLI_KEYLOG", key_times.to_str().unwrap()),
                ("FAKECLI_DRAW_INTERVAL_MS", "8"),
                ("FAKECLI_DRAW_IN_TWO_MS", "1"),
            ],
        );
        let answers = || {
            let read = std::fs::read(&keys).unwrap();
            read.windows(ATTRIBUTES_REPLY.len())
                .filter(|&bytes| bytes == ATTRIBUTES_REPLY)
                .count()
        };
        let drawn = answers();
        let sends: Vec<Sending> = (1..=5)
            .map(|number| begin_send(&home, &worker.id, &format!("{number}\nof five"), None))
            .collect();
        for send in sends {
            let receipt = send.receipt();
            assert_eq!(delivery_of(&receipt), typed_in(), "sync {sync}: {receipt}");
        }
        let drawn = answers() - drawn;
        assert!(drawn > 20, "sync {sync}: it drew {drawn} frames");
        // A send is answered once its message's Enter is written, and the CLI reads that next.
        wait_until(secs(10), || home.submitted_messages().len() >= 5);
        let submitted = home.submitted_messages();
        let mut texts: Vec<&str> = submitted
            .iter()
            .filter_map(|message| Some(message.split_once('\n')?.1))
            .collect();
        texts.sort();
        let expected: Vec<String> = (1..=5).map(|number| format!("{number}\nof five")).collect();
        let pasted: Vec<_> = expected.iter().map(|text| format!("{text} ")).collect();
        assert_eq!(texts, pasted, "sync {sync}: {submitted:?}");
        let wire = std::fs::read(keys).unwrap();
        let mut input = wire.as_slice();
        for _ in 0..5 {
            let paste_end = input
                .windows(PASTE_END.len())
                .position(|bytes| bytes == PASTE_END)
                .expect("bracketed paste");
            let after_paste = &input[paste_end + PASTE_END.len()..];
            let enter = after_paste
                .iter()
                .position(|&key| key == b'\r')
                .expect("submit");
            assert!(
                after_paste[..enter]
                    .windows(ATTRIBUTES_REPLY.len())
                    .any(|bytes| bytes == ATTRIBUTES_REPLY),
                "sync {sync}: expected a redraw after paste and before Enter"
            );
            input = &after_paste[enter + 1..];
        }
    }
}

/// Runs `facade attach` in a separate terminal for `agent`. Matching the agent's terminal size
/// keeps the CLI from redrawing when the window opens.
fn attached(home: &TestHome, agent: &str) -> TestTerminal {
    let (cols, rows) = facade_base::model::terminal::DEFAULT_TERMINAL_SIZE;
    let term = TestTerminal::spawn(
        home.command(&test_binaries().facade)
            .args(["attach", agent]),
        cols,
        rows,
    );
    assert!(
        term.wait_for(secs(30), |text| text.contains('❯')),
        "{}",
        term.text()
    );
    term
}

/// Starts a send of `text` to the paused agent `to` and waits until its paste, message `number`,
/// has begun: the CLI has not read it.
fn begin_paste(home: &TestHome, to: &str, text: &str, number: u64) -> Sending {
    let send = begin_send(home, to, text, None);
    assert!(
        wait_until(secs(30), || kept(home, number)
            .is_some_and(|kept| kept.4.is_some())),
        "#m{number}'s paste has not begun: {:?}\n{}",
        kept(home, number),
        home.daemon_log()
    );
    send
}

/// What a terminal reports with nothing typed does not stop a message that is going in: the wheel,
/// a mouse move, the focus, a modifier alone and a key let go. An attached terminal's focus reports
/// come the same way.
#[test]
fn a_message_goes_in_whatever_the_person_s_terminal_reports_meanwhile() {
    let home = TestHome::new("sendreports");
    let worker = home.start_named_fake("worker", &[]);
    let term = attached(&home, "worker");
    let mut wire = connect(&home);
    let reports = [
        ("the wheel", "\x1b[<64;6;8M"),
        ("a mouse move", "\x1b[<35;6;8M"),
        ("the focus", "\x1b[O\x1b[I"),
        (
            "a modifier alone",
            "\x1b[16;42;0;1;16;1_\x1b[16;42;0;0;0;1_",
        ),
        ("a key let go", "\x1b[13;28;13;0;0;1_"),
        ("the focus of an attached terminal", ""),
    ];
    for (index, (what, report)) in reports.into_iter().enumerate() {
        pause_process(worker.pid);
        let send = begin_paste(&home, "worker", what, index as u64 + 1);
        if report.is_empty() {
            term.send(b"\x1b[O\x1b[I");
            std::thread::sleep(std::time::Duration::from_millis(300));
        } else {
            type_raw(&mut wire, &worker.id, report);
        }
        resume_process(worker.pid);
        let receipt = send.receipt();
        assert_eq!(delivery_of(&receipt), typed_in(), "{what}: {receipt}");
        // Its Enter is written, and the CLI reads that and empties its input next.
        assert!(
            wait_until(secs(30), || home.submitted_messages().len() > index
                && home.inspect_agent("worker")["input"]["state"] == "usable"),
            "{what}: {}",
            home.screen("worker")
        );
    }
    let messages: Vec<String> = (1..=reports.len())
        .map(|number| {
            format!(
                "📨 Message m{number} from command line\n{} ",
                reports[number - 1].0
            )
        })
        .collect();
    assert_eq!(home.submitted_messages(), messages);
}

/// A message that waits behind the person's draft goes in once they submit it, though their Enter
/// key comes up, and their terminal reports its focus, while it goes in.
#[test]
fn a_message_goes_in_behind_the_draft_the_person_submits() {
    let home = TestHome::new("sendbehind");
    let worker = home.start_named_fake("worker", &[]);
    let term = attached(&home, "worker");
    let mut wire = connect(&home);
    term.send(b"my own prompt");
    assert!(
        term.wait_for(secs(10), |text| text.contains("❯ my own prompt")),
        "{}",
        term.text()
    );
    let send = begin_send(&home, "worker", "hello", None);
    wait_pending(&home, 1);
    term.send(b"\r");
    for _ in 0..12 {
        type_raw(&mut wire, &worker.id, "\x1b[13;28;13;0;0;1_");
        term.send(b"\x1b[I");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let receipt = send.receipt();
    assert_eq!(delivery_of(&receipt), typed_in(), "{receipt}");
    wait_until(secs(30), || home.submitted_messages().len() >= 2);
    assert_eq!(
        home.submitted_messages(),
        ["my own prompt", "📨 Message m1 from command line\nhello "]
    );
}

/// MSG-33, MSG-39. The CLI ignores the first Enter, leaving the draft in place. The typist takes
/// back only the symbol. After the second Enter submits the draft, the typist submits the waiting
/// message exactly once, even without a stored box.
#[test]
fn a_retracted_symbol_keeps_the_draft_and_the_waiting_message() {
    let home = TestHome::new("send-retract");
    let keys = home.folder().join("keys");
    home.start_named_fake(
        "worker",
        &[
            ("FAKECLI_IGNORE_FIRST_ENTER", "1"),
            ("FAKECLI_KEYS", keys.to_str().unwrap()),
        ],
    );
    type_draft(&home, "worker", "my draft");
    let mut wire = connect(&home);
    type_raw(&mut wire, "worker", "\r");
    let send = begin_send(&home, "worker", "after mine", None);
    assert!(wait_until(secs(10), || std::fs::read(&keys)
        .is_ok_and(|data| data.ends_with(b"\x7f"))));
    assert_eq!(
        std::fs::read(&keys).unwrap(),
        "my draft\r\x1b[200~📨\x1b[201~\x7f".as_bytes()
    );
    assert!(wait_until(secs(5), || {
        let screen = home.screen("worker");
        screen.contains("❯ my draft") && !screen.contains('📨')
    }));
    wait_pending(&home, 1);
    assert!(home.submitted_messages().is_empty());
    type_raw(&mut wire, "worker", "\r");
    let receipt = send.receipt();
    assert_eq!(delivery_of(&receipt), typed_in(), "{receipt}");
    assert_eq!(
        home.submitted_messages(),
        ["my draft", "📨 Message m1 from command line\nafter mine "]
    );
}

/// What the person types while a message goes in follows it: the message is submitted alone, and
/// their text is their own draft afterwards, every key in order, Ctrl+C with its effect.
#[test]
fn text_typed_while_a_message_goes_in_stays_the_person_s_own() {
    let home = TestHome::new("sendtyped");
    let keys = home.folder().join("keys");
    let worker = home.start_named_fake("worker", &[("FAKECLI_KEYS", keys.to_str().unwrap())]);
    let mut wire = connect(&home);
    let inspected = wire.call_ok("agent.inspect", json!({ "target": worker.id }));
    let target = &inspected["agent"]["reference"];
    let paused_at = std::time::Instant::now();
    pause_process(worker.pid);
    let send = begin_paste(&home, "worker", "hello", 1);
    // Typing calls on one connection reach this target in order. Send the burst before
    // polling for replies so the CLI can resume within the paste's bounded hold.
    // The CSI-u Escape stays a separate key even when the CLI reads it together with Enter.
    let requests = [
        "w", "r", "o", "n", "g", "\x03", "m", "i", "n", "e", "\x1b[27u",
    ]
    .map(|key| {
        let raw = facade_base::base64::encode(key.as_bytes());
        wire.send(
            "call",
            json!({ "op": "agent.type", "args": {
                "target": target, "input": { "kind": "raw", "raw": raw }
            } }),
        )
    });
    for id in requests {
        let typed = wire
            .wait_for_response(id, LOADED_TIMEOUT)
            .expect("the agent accepted a key");
        assert!(typed["result"].is_object(), "{typed}");
    }
    let paused_for = paused_at.elapsed();
    resume_process(worker.pid);
    let receipt = send.receipt();
    assert_eq!(
        delivery_of(&receipt),
        typed_in(),
        "{receipt}\nCLI paused for {paused_for:?}, keys read: {:?}\n{}",
        std::fs::read_to_string(&keys),
        home.screen("worker")
    );
    assert!(
        wait_for_screen_text(&home, "worker", "❯ mine"),
        "{}",
        home.screen("worker")
    );
    let message = "📨 Message m1 from command line\nhello ";
    assert_eq!(home.submitted_messages(), [message], "the message alone");
    assert!(
        wait_until(secs(5), || std::fs::read(&keys)
            .unwrap()
            .ends_with(b"\rwrong\x03mine\x1b[27u")),
        "{:?}",
        String::from_utf8_lossy(&std::fs::read(&keys).unwrap())
    );
    type_raw(&mut wire, &worker.id, "\r");
    assert!(
        wait_until(secs(5), || home.submitted_messages().len() == 2),
        "{}",
        home.screen("worker")
    );
    assert_eq!(home.submitted_messages(), [message, "mine"]);
}

/// Messages keep going in between the lines a person types and submits, each alone, and every line
/// is submitted as it was typed.
#[test]
fn msg_28_messages_and_a_person_s_lines_go_in_one_at_a_time() {
    let home = TestHome::new("sendlines");
    home.start_named_fake("worker", &[]);
    let term = attached(&home, "worker");
    let sends: Vec<Sending> = (0..12)
        .map(|n| begin_send(&home, "worker", &format!("message {n}"), None))
        .collect();
    let lines: Vec<String> = (0..4).map(|n| format!("line {n} of mine")).collect();
    for line in &lines {
        for key in line.bytes() {
            term.send(&[key]);
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        term.send(b"\r");
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    for send in sends {
        let receipt = send.receipt();
        assert_eq!(delivery_of(&receipt), typed_in(), "{receipt}");
    }
    wait_until(secs(30), || home.submitted_messages().len() >= 16);
    let submitted = home.submitted_messages();
    let typed: Vec<&String> = submitted
        .iter()
        .filter(|text| !text.starts_with("📨"))
        .collect();
    assert_eq!(typed, lines.iter().collect::<Vec<_>>(), "{submitted:?}");
    let messages = submitted
        .iter()
        .filter(|text| text.starts_with("📨") && !text.contains("of mine"))
        .count();
    assert_eq!(messages, 12, "{submitted:?}");
}

/// MSG-16. Seeing the body in the terminal can precede the terminal receipt.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses the debug hold on message submission"
)]
fn msg_16_last_excludes_a_paste_until_terminal_delivery() {
    let home = TestHome::new("read-while-typing");
    home.fault("hold-message-enter", "");
    let worker = home.start_named_fake("worker", &[]);
    let mut tools = McpTestClient::open_configured(&home, &worker.id);
    let sent = begin_send(&home, "worker", "read once", None);
    assert!(wait_for_screen_text(&home, "worker", "[Pasted text #1"));
    assert!(read_messages(&mut tools, json!({"last": 1})).is_empty());
    assert!(read_messages(&mut tools, json!({})).is_empty());
    assert!(home.submitted_messages().is_empty());
    std::fs::remove_file(home.path.join("framework/hold-message-enter")).unwrap();
    assert_eq!(delivery_of(&sent.receipt()), typed_in());
    let history = read_messages(&mut tools, json!({"last": 1}));
    assert_eq!(ids(&history), ["m1"]);
    assert_eq!(history[0]["text"], "read once");
    assert_eq!(
        home.submitted_messages(),
        ["📨 Message m1 from command line\nread once "]
    );
}

/// MSG-16, MSG-33. `read_messages` skips a message while the typist probes the input box with 📨.
/// Once the typist sees the symbol beside the person's draft and retracts it, reading the message
/// delivers it. The sender gets a read receipt, and the typist never types the message.
#[test]
fn msg_16_a_read_delivers_a_waiting_message_so_it_is_never_typed() {
    let home = TestHome::new("sendread");
    let worker = home.start_named_fake("worker", &[]);
    let other = home.start_named_fake("other", &[]);
    type_draft(&home, "worker", "my draft");
    let mut tools = tools_of(&home, &worker.id);
    // A message to another agent is not in this inbox.
    assert_eq!(
        home.run_facade_ok(&["send", "other", "not for a1", "-w"])
            .trim(),
        delivered(&home, &other.id, "m1")
    );
    // Pause the CLI so it cannot display 📨 before we read the inbox.
    pause_process(worker.pid);
    let send = begin_paste(&home, "worker", "read me", 2);
    let early = read_messages(&mut tools, json!({}));
    assert!(
        early.is_empty(),
        "read_messages returned messages during the paste: {early:?}"
    );
    resume_process(worker.pid);
    assert!(
        wait_until(secs(30), || kept(&home, 2)
            .is_some_and(|kept| kept.0 == "pending" && kept.4.is_none())),
        "m2 did not return to the pending state with no paste in progress: {:?}\n{}",
        kept(&home, 2),
        home.daemon_log()
    );
    let refused = tools.call("read_messages", json!({ "timeout_seconds": 30 }));
    assert_eq!(refused["status"], "failure", "{refused}");
    assert_eq!(refused["reason"], "unsupported", "{refused}");
    assert_eq!(
        refused["message"],
        "read_messages cannot wait for a managed agent. This call did not check your inbox. \
         End your turn to receive messages as input."
    );
    let read = read_messages(&mut tools, json!({}));
    assert_eq!(read.len(), 1, "{read:?}, kept as {:?}", kept(&home, 2));
    assert_eq!(
        read,
        [json!({
            "id": "m2", "from": "command_line", "from_name": "command line",
            "at": read[0]["at"], "text": "read me"
        })]
    );
    let receipt = send.receipt();
    assert_eq!(
        delivery_of(&receipt),
        (json!("success"), Value::Null, json!("none"), json!("read")),
        "{receipt}"
    );
    // The draft clears and a later message goes in alone: the one read was dropped from the typist.
    home.erase_typed("worker", "my draft");
    assert_eq!(
        home.run_facade_ok(&["send", "worker", "next", "-w"]).trim(),
        delivered(&home, &worker.id, "m3")
    );
    assert_eq!(
        home.submitted_messages(),
        [
            "📨 Message m1 from command line\nnot for a1 ",
            "📨 Message m3 from command line\nnext "
        ]
    );
    assert!(
        read_messages(&mut tools, json!({})).is_empty(),
        "nothing is returned twice"
    );
    assert_eq!(
        ids(&read_messages(&mut tools, json!({ "last": 10 }))),
        ["m2", "m3"],
        "the inbox holds what was read and what was typed, and nothing sent elsewhere"
    );
}

#[test]
fn life_19_rename_trims_a_name_and_gives_a_blank_one_a_default() {
    let home = TestHome::new("rename");
    let worker = home.start_named_fake("worker", &[]);
    home.start_named_fake("other", &[]);
    let worker_address = address(&home, &worker.id);
    let original = home.inspect_agent(&worker_address);
    let reference = &original["agent"]["reference"];
    let mut agents = DaemonTestClient::open(&home);
    agents.hello("terminal", DAEMON_API_VERSIONS, json!({}));
    let watch =
        agents.request("watch", json!({ "topic": "agents", "args": {} }))["result"]["watch"]
            .as_u64()
            .unwrap();
    assert_eq!(
        home.run_facade_ok(&["rename", &worker_address, "  Neo  "]),
        format!("Renamed \"worker\" to \"Neo\" ({worker_address}).\n")
    );
    let updated = |name: &str| {
        agents.changes(watch).iter().any(|changed| {
            changed["change"]["kind"] == "updated" && changed["change"]["agent"]["name"] == name
        })
    };
    assert!(
        wait_until(secs(10), || updated("Neo")),
        "{:?}",
        agents.changes(watch)
    );
    let table = home.list_table();
    assert!(
        table
            .row("Name", "Neo")
            .is_some_and(|row| table.cell(row, "Reference") == worker_address),
        "{table:?}"
    );
    let shell_readback = home.run_facade_ok(&["status", &worker_address]);
    assert_eq!(
        shell_readback.lines().next().unwrap(),
        format!("Neo ({worker_address})")
    );
    let sent =
        tools_of(&home, &worker.id).call("send_message", json!({ "to": "other", "text": "hi" }));
    assert_eq!(sent["status"], "success", "{sent}");
    assert!(wait_for_screen_text(&home, "other", "hi"));
    assert_eq!(
        home.submitted_messages(),
        [format!("📨 Message m1 from Neo ({worker_address})\nhi ")],
        "a message carries its sender's name when it was sent"
    );
    let blank = home.run_facade(&["rename", "a1", " "]);
    assert_eq!(blank.status.code(), Some(2));
    assert!(blank.stdout.is_empty());
    assert!(
        stderr(&blank).contains("The agent name cannot be blank."),
        "{}",
        stderr(&blank)
    );
    assert_eq!(home.agent_record("a1").unwrap()["name"], "Neo");

    let chosen = agents.call_ok(
        "agent.rename",
        json!({ "target": reference, "name": "Renamed over the API" }),
    );
    assert_eq!(chosen["agent"]["reference"], *reference, "{chosen}");
    assert_eq!(chosen["agent"]["name"], "Renamed over the API", "{chosen}");
    let read_back = agents.call_ok("agent.inspect", json!({ "target": reference }));
    assert_eq!(read_back["agent"]["reference"], *reference, "{read_back}");
    assert_eq!(read_back["agent"]["address"], worker_address, "{read_back}");
    assert_eq!(
        read_back["agent"]["name"], "Renamed over the API",
        "{read_back}"
    );
    assert_eq!(read_back["agent"]["pid"], worker.pid, "{read_back}");
    let renamed = agents.call_ok("agent.rename", json!({ "target": "a1", "name": " " }));
    let name = renamed["agent"]["name"]
        .as_str()
        .expect("the replacement name");
    assert!(
        !name.is_empty() && name != "Neo" && name != "Renamed over the API",
        "{renamed}"
    );
    assert_eq!(
        home.agent_from_watch(name).unwrap()["reference"]["agent_id"],
        "a1"
    );
    let unknown = home.run_facade(&["rename", "nobody", "x"]);
    assert!(
        unknown.status.code() == Some(1)
            && stderr(&unknown)
                == "Error: No agent or guest matches \"nobody\".\n  Tip: Run 'facade list' to find an agent.\n",
        "{}",
        stderr(&unknown)
    );
}

/// A `facade` command run in an agent's terminal acts as the command line, whatever of the agent it
/// finds there: its `FACADE_AGENT`, or the session its CLI names. Its message is signed by the
/// command line.
#[test]
fn a_command_in_an_agent_s_terminal_acts_as_the_command_line() {
    let home = TestHome::new("actsfor");
    let session = "0a1b2c3d-1111-2222-3333-444455556666";
    let worker = home.start_named_fake("worker", &[("FAKECLI_SESSION", session)]);
    home.start_named_fake("other", &[]);
    assert!(
        wait_until(secs(10), || home
            .agent_record(&worker.id)
            .is_some_and(|agent| agent["session"] == session)),
        "{:?}",
        home.agent_record(&worker.id)
    );
    let sent = home
        .command(&test_binaries().facade)
        .env("FACADE_AGENT", &worker.id)
        .env("CODEX_SESSION_ID", session)
        .args(["send", "other", "from a terminal", "-w"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(sent.status.success(), "{}", stderr(&sent));
    assert!(
        wait_until(secs(30), || !home.submitted_messages().is_empty()),
        "the receiving CLI records the submitted message"
    );
    assert_eq!(
        home.submitted_messages(),
        ["📨 Message m1 from command line\nfrom a terminal "]
    );
}

#[test]
fn dapi_23_msg_2_shell_17_shell_send_saves_behind_a_draft_and_waits_for_delivery_when_requested() {
    let home = TestHome::new("shell-send-modes");
    let worker = home.start_named_fake("worker", &[]);
    type_draft(&home, "worker", "my draft");

    let saved = home.run_facade(&["send", "worker", "saved behind the draft"]);
    assert_eq!(saved.status.code(), Some(0), "{}", stderr(&saved));
    assert!(saved.stderr.is_empty(), "{}", stderr(&saved));
    let id = receipt_id(&home, &worker.id, "m1");
    let recipient = address(&home, &worker.id);
    assert_eq!(
        stdout(&saved),
        format!("Saved {id} in worker ({recipient})'s inbox.\n")
    );
    assert!(home.submitted_messages().is_empty());
    assert!(home.screen("worker").contains("my draft"));

    home.erase_typed("worker", "my draft");
    let waited = home.run_facade(&["send", "worker", "waited for delivery", "-w"]);
    assert_eq!(waited.status.code(), Some(0), "{}", stderr(&waited));
    assert!(waited.stderr.is_empty(), "{}", stderr(&waited));
    assert_eq!(
        stdout(&waited),
        format!("{}\n", delivered(&home, &worker.id, "m2"))
    );
    assert!(wait_for_screen_text(&home, "worker", "waited for delivery"));
    assert_eq!(
        home.submitted_messages(),
        [
            "📨 Message m1 from command line\nsaved behind the draft ",
            "📨 Message m2 from command line\nwaited for delivery ",
        ]
    );
}

#[test]
fn msg_11_13_shell_receives_only_the_first_linked_reply_from_the_managed_recipient() {
    let home = TestHome::new("shell-send-managed-reply");
    let worker = home.start_named_fake("worker", &[]);
    let other = home.start_named_fake("c1", &[]);
    let machine = home.hello_result().unwrap()["machine_id"]
        .as_str()
        .unwrap()
        .to_owned();
    home.run_facade_ok(&["machine", "rename", &machine, "desk"]);
    let mut worker_tools = tools_of(&home, &worker.id);
    let mut other_tools = tools_of(&home, &other.id);

    let request = "请检查构建\n\n  Keep the indentation.";
    let shell = send_in_background(&home, &["worker", request, "-r"]);
    // Wait for the terminal submission and the inbox entry before sending a linked reply.
    let mut inbox = Vec::new();
    assert!(
        wait_until(secs(10), || {
            if home.submitted_messages().is_empty() {
                return false;
            }
            inbox = read_messages(&mut worker_tools, json!({"last": 1}));
            !inbox.is_empty()
        }),
        "{}",
        home.daemon_log()
    );
    assert_eq!(inbox.len(), 1, "{inbox:?}");
    let original = &inbox[0];
    assert_eq!(original["id"], "m1", "{original}");
    assert_eq!(original["from"], "c1@desk", "{original}");
    assert_eq!(original["text"], request, "{original}");
    assert_eq!(
        home.submitted_messages(),
        [format!(
            "📨 Message m1 from command line (c1@desk)\n{request} "
        )]
    );

    let reply = "完成 ✓\n\n  Second line";
    let linked = json!({"to": original["from"], "reply_to": original["id"], "text": reply});
    let wrong_actor = other_tools.call("send_message", linked.clone());
    assert_eq!(wrong_actor["status"], "failure", "{wrong_actor}");
    let without_link = worker_tools.call(
        "send_message",
        json!({"to": original["from"], "text": "must not reach the agent named c1"}),
    );
    assert_eq!(without_link["reason"], "invalid_argument", "{without_link}");
    assert!(read_messages(&mut other_tools, json!({"last": 1})).is_empty());
    let mismatched = worker_tools.call(
        "send_message",
        json!({
            "to": "#c2@desk", "reply_to": original["id"], "text": "wrong link",
        }),
    );
    assert_eq!(mismatched["reason"], "invalid_argument", "{mismatched}");

    let sent = worker_tools.call("send_message", linked.clone());
    assert_eq!(sent["status"], "success", "{sent}");
    assert_eq!(sent["data"]["delivery"], "returned_to_request", "{sent}");
    let output = output_within(shell, secs(10)).expect("the linked reply ends the command");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
    // The reply ends with a line break, so the shell's prompt starts on a line of its own.
    assert_eq!(output.stdout, format!("{reply}\n").as_bytes());

    let duplicate = worker_tools.call("send_message", linked);
    assert_eq!(duplicate["status"], "failure", "{duplicate}");
    assert_eq!(duplicate["reason"], "ended", "{duplicate}");
}

#[test]
fn msg_14_a_guest_can_answer_shell_and_a_late_reply_exceeds_the_same_delivery_and_reply_budget() {
    use std::time::Instant;

    let home = TestHome::new("shell-send-guest");
    let mut guest = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
    let roster = guest.call("list_agents", json!({}));
    assert_eq!(roster["status"], "success", "{roster}");
    let guest_address = roster["data"]["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["type"] == "guest")
        .expect("the isolated Guest")["id"]
        .as_str()
        .unwrap();
    let machine = home.hello_result().unwrap()["machine_id"]
        .as_str()
        .unwrap()
        .to_owned();
    home.run_facade_ok(&["machine", "rename", &machine, "desk"]);
    let (guest_id, _) = guest_address.split_once('@').unwrap();
    let target = format!("{guest_id}@desk");

    let mut shell = send_in_background(&home, &[&target, "answer in UTF-8", "-r"]);
    let inbox = read_messages(&mut guest, json!({"timeout_seconds": 10}));
    assert_eq!(inbox.len(), 1, "{inbox:?}");
    assert_eq!(inbox[0]["id"], "m1");
    assert_eq!(inbox[0]["from"], "c1@desk");
    assert_eq!(inbox[0]["text"], "answer in UTF-8");
    assert!(
        shell.try_wait().unwrap().is_none(),
        "reading only completes delivery"
    );
    let reply = "café ☕\n下一行\n";
    let sent = guest.call(
        "send_message",
        json!({
            "to": "#c1", "reply_to": inbox[0]["id"], "text": reply,
        }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    assert_eq!(sent["data"]["delivery"], "returned_to_request", "{sent}");
    let output = output_within(shell, secs(10)).expect("the Guest reply ends the command");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
    // A reply that ends with a line break gets no second one.
    assert_eq!(output.stdout, reply.as_bytes());

    let began = Instant::now();
    let shell = send_in_background(
        &home,
        &[&target, "read late in the budget", "-r", "-t", "6"],
    );
    // Leave half of the six seconds for delivery, then read without answering.
    std::thread::sleep(secs(3));
    let inbox = read_messages(&mut guest, json!({"timeout_seconds": 2}));
    assert_eq!(inbox.len(), 1, "{inbox:?}");
    assert_eq!(inbox[0]["from"], "c3@desk");
    assert_eq!(inbox[0]["id"], "m3");
    assert_eq!(inbox[0]["text"], "read late in the budget");
    let remaining = secs(8).saturating_sub(began.elapsed());
    let output =
        output_within(shell, remaining).expect("delivery and reply share the six-second budget");
    assert!(
        began.elapsed() >= secs(5),
        "the reply wait ended before its deadline"
    );
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(output.stdout.is_empty(), "{}", stdout(&output));
    assert_eq!(
        stderr(&output),
        "Error: No reply to m3@desk was received within 6 seconds. The message was delivered.\n"
    );
    let late = guest.call(
        "send_message",
        json!({
            "to": "c3", "reply_to": inbox[0]["id"], "text": "too late",
        }),
    );
    assert_eq!(late["status"], "failure", "{late}");
    assert_eq!(late["reason"], "ended", "{late}");
}

fn cancel_send_at(home: &TestHome, gate: &str, wait_for: Option<&str>) -> Value {
    home.start_facade_with(&[("FACADE_TEST_GATES", gate)]);
    home.start_named_fake("worker", &[]);
    let mut args = json!({
        "to": "worker", "text": "cancel the send", "request_id": "cancel-send", "time_left_ms": 15_000,
    });
    if let Some(wait_for) = wait_for {
        args["wait_for"] = json!(wait_for);
    }
    let mut shell = connect(home);
    let send = shell.send("call", json!({"op": "agent.send", "args": args}));
    home.wait_for_gate(gate);
    let cancelled = shell.request("cancel", json!({"id": send}));
    home.release_gate(gate);
    assert_eq!(cancelled["result"], json!({}), "{cancelled}");
    let reply = shell
        .wait_for_response(send, secs(10))
        .expect("the interrupted send answers");
    assert_eq!(error_reason(&reply), "cancelled", "{reply}");
    reply
}

#[test]
fn dapi_40_msg_21_an_explicit_send_cancelled_before_paste_keeps_its_assigned_reference() {
    let home = TestHome::new("shell-send-early-cancel");
    let reply = cancel_send_at(&home, "before-paste-begins", Some("delivery"));
    let machine = &home.hello_result().unwrap()["machine_id"];
    let details = &reply["error"]["data"]["details"];
    assert!(home.submitted_messages().is_empty());
    assert!(details.get("delivered_via").is_none(), "{reply}");
    assert_eq!(
        details["message_ref"],
        json!({"message_id": "m1", "machine_id": machine}),
        "{reply}"
    );
}

#[test]
fn a_legacy_send_cancelled_before_paste_omits_delivery_facts() {
    let home = TestHome::new("legacy-send-early-cancel");
    let reply = cancel_send_at(&home, "before-paste-begins", None);
    let details = &reply["error"]["data"]["details"];
    assert!(home.submitted_messages().is_empty());
    assert!(details.get("message_ref").is_none(), "{reply}");
    assert!(details.get("delivered_via").is_none(), "{reply}");
}

#[test]
fn dapi_40_a_result_wait_interrupted_after_delivery_reports_both_facts() {
    let home = TestHome::new("shell-send-late-cancel");
    let reply = cancel_send_at(&home, "before-send-answer", Some("result"));
    let machine = &home.hello_result().unwrap()["machine_id"];
    let details = &reply["error"]["data"]["details"];
    assert_eq!(
        details["message_ref"],
        json!({"message_id": "m1", "machine_id": machine}),
        "{reply}"
    );
    assert_eq!(details["delivered_via"], "terminal", "{reply}");
    assert_eq!(home.submitted_messages().len(), 1);
}

#[test]
fn dapi_25_a_result_wait_that_times_out_after_delivery_reports_both_facts() {
    let home = TestHome::new("shell-send-wire-timeout");
    home.start_named_fake("worker", &[]);
    let machine = &home.hello_result().unwrap()["machine_id"];
    let answer = connect(&home).call(
        "agent.send",
        json!({
            "to": "worker", "text": "deliver without an answer", "wait_for": "result",
            "request_id": "no-reply", "time_left_ms": 3_000,
        }),
    );
    assert_eq!(error_reason(&answer), "reply_timeout", "{answer}");
    let details = &answer["error"]["data"]["details"];
    assert_eq!(
        details["message_ref"],
        json!({"message_id": "m1", "machine_id": machine}),
        "{answer}"
    );
    assert_eq!(details["delivered_via"], "terminal", "{answer}");
    assert_eq!(home.submitted_messages().len(), 1);
}

/// A delivery to a CLI that never reads its input fails by its deadline without Enter. Earlier
/// keys must show their effect before a paste can begin, even if ConPTY accepts the keys. The second
/// message withdraws without typing. The box never showed, so the first fails as input_unknown
/// (MSG-54). If the CLI starts reading again, a paste that reached the terminal stays in its
/// input, and the next message waits for it (MSG-37).
///
/// A Windows console takes the keys though the CLI reads none, so there the first message begins
/// 2.5 seconds after them (MSG-29) and writes its symbol. That moves its deadline to 29.5 seconds
/// from then (MSG-55), and it fails as submission_unconfirmed, partly written, still without Enter.
#[test]
fn a_message_to_a_cli_that_reads_no_input_fails_within_30_seconds_and_is_never_submitted() {
    let home = TestHome::new("sendunread");
    let deaf = home.start_named_fake("deaf", &[("FAKECLI_IGNORE_INPUT", "1")]);
    let mut wire = connect(&home);
    let target = home.inspect_agent(&deaf.id)["agent"]["reference"].clone();
    let waiting = wire.call(
        "agent.type",
        json!({
            "target": target, "input": {
                "kind": "raw", "raw": facade_base::base64::encode(&vec![b'w'; 960 * 1024]),
            },
        }),
    );
    assert!(waiting["result"].is_object(), "{waiting}");
    let started = std::time::Instant::now();
    let send = begin_send(&home, "deaf", &"x".repeat(4000), None);
    // A second message waits behind the first's stuck paste: nothing of it is typed, so it is
    // withdrawn at its deadline.
    std::thread::sleep(secs(1));
    let second_started = std::time::Instant::now();
    let second = begin_send(&home, "deaf", "behind", None);
    let sent = send.receipt();
    let delivery = &sent["message"]["delivery"];
    let took = started.elapsed();
    // MSG-20. 29.5 seconds, half a second of graces and as much to spare, from the save or, where
    // the paste began, from its start.
    let begins = std::time::Duration::from_millis(if cfg!(windows) { 2_500 } else { 0 });
    assert!(
        sent["message"]["message_id"] == "m1"
            && delivery["status"] == "failure"
            && took < begins + std::time::Duration::from_millis(30_500),
        "answered after {took:?}: {sent}"
    );
    // MSG-19. The second has its own deadline, met by when its answer came, not by when it is
    // read here.
    let due = second_started + std::time::Duration::from_millis(30_500);
    let Sending(wire, call) = second;
    let (behind, _) = wire
        .wait_for_start_response_until(call, due)
        .expect("the second message is answered by its own deadline");
    let behind = &behind["result"];
    assert_eq!(
        (
            &behind["withdrawn"],
            &behind["message"]["message_id"],
            &behind["message"]["delivery"]["status"],
            &behind["message"]["delivery"]["text_written"]
        ),
        (
            &json!(true),
            &json!("m2"),
            &json!("failure"),
            &json!("none")
        ),
        "m1 delivery: {delivery}, m2 receipt: {behind}"
    );
    // MSG-54. Keys tell nothing about the box, and neither they nor a symbol were drawn.
    let first = if cfg!(windows) {
        let reason = json!("submission_unconfirmed");
        (Value::Null, reason, json!("partial"))
    } else {
        (json!(true), json!("input_unknown"), json!("none"))
    };
    assert_eq!(
        (
            &sent["withdrawn"],
            &delivery["reason"],
            &delivery["text_written"],
            &delivery["enter_written"],
        ),
        (&first.0, &first.1, &first.2, &json!(false)),
        "{sent}"
    );
    assert!(home.submitted_messages().is_empty());
    unseen_header_writes_never_include_a_body_or_enter();
}

fn unseen_header_writes_never_include_a_body_or_enter() {
    let home = TestHome::new("sendlateread");
    home.start_facade_with(&[("FACADE_TEST_DELIVERY_MS", "5000")]);
    let read_gate = home.folder().join("read-input");
    let keys = home.folder().join("keys");
    let worker = home.start_named_fake(
        "worker",
        &[
            ("FAKECLI_READ_GATE", read_gate.to_str().unwrap()),
            ("FAKECLI_KEYS", keys.to_str().unwrap()),
        ],
    );
    let first_text = "expired first message";
    let second_text = "the next message";
    let first = begin_send(&home, "worker", first_text, None).receipt();
    assert_eq!(
        (
            &first["message"]["message_id"],
            &first["message"]["delivery"]["status"],
            &first["message"]["delivery"]["enter_written"],
        ),
        (&json!("m1"), &json!("failure"), &json!(false)),
        "{first}"
    );
    assert!(std::fs::read(&keys).unwrap().is_empty());

    // MSG-33, MSG-37. The unread header has never appeared. It is not a
    // known draft. Each send can write only its first character here.
    assert_eq!(first["message"]["delivery"]["text_written"], "partial");
    let second = begin_send(&home, "worker", second_text, None);
    wait_pending(&home, 2);
    let second = second.receipt();
    assert_eq!(second["message"]["message_id"], "m2", "{second}");
    assert_eq!(
        delivery_of(&second),
        (
            json!("failure"),
            json!("submission_unconfirmed"),
            json!("partial"),
            Value::Null
        ),
        "{second}"
    );
    assert_eq!(second["message"]["delivery"]["enter_written"], false);
    std::fs::write(read_gate, []).unwrap();
    assert!(wait_for_screen_text(&home, &worker.address, "📨📨"));
    assert!(home.submitted_messages().is_empty());
    assert_eq!(
        std::fs::read(&keys).unwrap(),
        "\x1b[200~📨\x1b[201~".repeat(2).as_bytes()
    );

    // Someone clears the input, and the next message goes in.
    type_raw(&mut connect(&home), &worker.address, "\x03");
    // MSG-39. Ctrl+C alone cannot establish that the line was cleared.
    assert!(wait_until(
        secs(35),
        || home.inspect_agent("worker")["input"]["state"] == "usable"
    ));
    let third_text = "after the input was cleared";
    let third = begin_send(&home, "worker", third_text, None).receipt();
    assert_eq!(delivery_of(&third), typed_in(), "{third}");
    assert!(wait_until(secs(5), || !home
        .submitted_messages()
        .is_empty()));
    assert_eq!(
        home.submitted_messages(),
        [format!("📨 Message m3 from command line\n{third_text} ")]
    );
}

/// MSG-23, MSG-33, MSG-54 and SHELL-18. A program has requested bracketed paste and
/// turned it off. It still takes the person's keys. Automatic delivery waits for
/// the program to take its input back, even with a usable screen.
#[test]
fn msg_54_a_suspended_paste_reports_why_it_holds_delivery() {
    let home = TestHome::new("unrecognized-composer");
    home.start_facade_with(&[("FACADE_TEST_DELIVERY_MS", "1500")]);
    let modes = home.folder().join("modes");
    std::fs::write(&modes, b"\x1b[?2004h\x1b[?2004l").unwrap();
    let keys = home.folder().join("keys");
    let started = home
        .command(&test_binaries().facade)
        .env("FAKECLI_SCREEN_FILE", &modes)
        .env("FAKECLI_UNANNOUNCED_PASTE", "1")
        .env("FAKECLI_KEYS", &keys)
        .args(["start", "-d", "--name", "worker", "fake"])
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    assert!(wait_for_screen_text(&home, "worker", "❯"));
    let worker = home.started_agent(&stdout(&started));
    let address = &worker.address;
    let input = home.inspect_agent("worker")["input"].clone();
    assert_eq!(input["state"], "usable", "{input}");
    let status = home.run_facade_ok(&["status", "worker"]);
    assert!(!status.contains("Message input"), "{status}");
    let shell = home.run_facade(&["send", "-w", "-t", "10", "worker", "a Shell send"]);
    assert!(!shell.status.success());
    assert_eq!(
        stderr(&shell),
        format!(
            "Error: Could not deliver {} to worker ({address}). Facade Framework could not \
             recognize the recipient's message input.\n  \
             Tip: Check the recipient's terminal with 'facade attach {address}' or \
             'facade screen {address}', then try again.\n",
            receipt_id(&home, &worker.id, "m1")
        )
    );
    // MSG-54: the daemon logs the failure with what the input showed, the CLI and the screen
    // record to look at.
    let warning = format!(
        "failed (input_unknown): {}; cli fake; screen ",
        input["evidence"].as_str().unwrap()
    );
    assert!(
        wait_until(LOADED_TIMEOUT, || home.daemon_log().lines().any(
            |line| line.contains("#command_line m1 to #") && line.contains(&warning)
        )),
        "{}",
        home.daemon_log()
    );

    let mut guest = McpTestClient::open_guest(&home, "claude", &[]);
    let sent = guest.call(
        "send_message",
        json!({"to": "worker", "text": "a Guest send"}),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    let mut inbox = Value::Null;
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            inbox = guest.call("read_messages", json!({"last": 10}));
            inbox["data"]["messages"].as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    row["text"].as_str().is_some_and(|text| {
                        text.contains("input could not be confirmed as empty before the deadline.")
                            && text.contains("Check the recipient's terminal before resending.")
                    })
                })
            })
        }),
        "{inbox}"
    );
    assert!(std::fs::read(&keys).unwrap().is_empty());

    std::fs::write(&modes, b"\x1b[?2004h").unwrap();
    type_raw(&mut connect(&home), "worker", "/fake screen\r");
    assert!(wait_until(secs(10), || home.submitted_messages() == ["/fake screen"]));
    type_raw(&mut connect(&home), "worker", "the person's draft");
    assert!(wait_for_screen_text(&home, "worker", "the person's draft"));
    assert_eq!(
        std::fs::read(&keys).unwrap(),
        b"/fake screen\rthe person's draft"
    );
    home.run_facade_ok(&["type", "worker", "-k", "Enter"]);
    home.run_facade_ok(&["send", "-w", "worker", "after the composer returned"]);
    let taken = home.submitted_messages();
    assert_eq!(taken.len(), 3, "{taken:?}");
    assert_eq!(taken[1], "the person's draft");
    assert!(
        taken[2].ends_with("\nafter the composer returned "),
        "{taken:?}"
    );
}

/// A recipient removed while a send waits for its answer takes the message's record with it: the
/// send still answers, with the message as it was settled.
#[test]
fn a_send_whose_recipient_is_removed_before_its_answer_still_answers() {
    let home = TestHome::new("sendremoved");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-send-answer")]);
    let worker = home.start_named_fake("worker", &[]);
    let receipt = delivered(&home, &worker.id, "m1");
    let send = send_in_background(&home, &["worker", "hello", "-w"]);
    home.wait_for_gate("before-send-answer");
    home.remove_agent("worker");
    home.release_gate("before-send-answer");
    let sent = output_within(send, secs(10)).expect("facade send answers");
    assert_eq!(stdout(&sent).trim(), receipt, "{}", stderr(&sent));
}

/// A message longer than 8,000 characters or 540 lines is refused before it is kept or numbered, in
/// the same words whoever receives it. The longest is taken, by Antigravity too, the CLI that takes
/// a paste slowest.
#[test]
fn msg_3_a_message_too_long_for_any_cli_is_refused_before_it_is_kept() {
    let home = TestHome::new("sendlong");
    let programs = home.path.join("programs");
    std::fs::create_dir_all(&programs).unwrap();
    install_program(&programs, "agy", &test_binaries().fakecli);
    let path = format!(
        "{}{PATH_SEPARATOR}{}",
        programs.display(),
        home.path_with_test_programs()
    );
    let started = home
        .command(&test_binaries().facade)
        .args(["start", "-d", "--name", "slow", "agy"])
        .env("PATH", path)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    home.start_named_fake("quick", &[]);
    let lines = |count: usize| vec!["x"; count].join("\n");
    for agent in ["slow", "quick"] {
        let refused = home.run_facade(&["send", agent, &lines(541)]);
        assert_eq!(refused.status.code(), Some(2), "{}", stdout(&refused));
        assert!(
            stderr(&refused).contains(
                "The message is too long (1,081 characters, 541 lines).\n  Tip: Limit the message to 8,000 characters and 540 lines."
            ),
            "{}",
            stderr(&refused)
        );
    }
    // The longest is taken, under the first number: the refusals kept none and took no number.
    let taken = begin_send(&home, "slow", &lines(540), None);
    assert!(
        !taken.answered_within(std::time::Duration::from_millis(100)),
        "it is being delivered"
    );
    let receipt = taken.receipt();
    assert_eq!(receipt["message"]["message_id"], "m1", "{receipt}");
}

/// `facade send` takes its options before the text or after it, and a usage error shows them
/// first, as its help does.
#[test]
fn send_takes_its_options_before_or_after_the_text() {
    let home = TestHome::new("send-options");
    let refused = home.run_facade(&["send", "--bogus", "ada", "hi"]);
    assert_eq!(
        (refused.status.code(), stderr(&refused)),
        (
            Some(2),
            "Error: Unknown option '--bogus'.\n\
             Usage: facade send [OPTIONS] <RECIPIENT> <TEXT>\n  \
             Tip: Run 'facade send --help' for examples and options.\n"
                .into()
        )
    );
    let ada = home.start_named_fake("ada", &[]);
    for (args, number) in [
        (&["send", "-w", "ada", "options first"][..], "m1"),
        (&["send", "ada", "options last", "-w"], "m2"),
    ] {
        assert_eq!(
            home.run_facade_ok(args).trim(),
            delivered(&home, &ada.id, number),
            "facade {args:?}"
        );
    }
}

/// A CLI that reads its keys as a console gives them, as Codex does on Windows, takes no paste: its
/// Enter submits, and Shift+Enter breaks the line. A message's line breaks never act as its Enter:
/// the message reaches it whole, once.
#[cfg(windows)]
#[test]
fn a_message_s_line_breaks_are_not_the_enter_of_a_cli_that_reads_console_keys() {
    let home = TestHome::new("consolekeys");
    let programs = home.folder().join("programs");
    install_program(&programs, "codex", &test_binaries().fakecli);
    let path = format!("{}{PATH_SEPARATOR}{}", programs.display(), home.test_path());
    let relay = home
        .path
        .join("framework/bin")
        .join(program_name("facade-mcp"));
    let started = home
        .command(&test_binaries().facade)
        .env("PATH", &path)
        .env("FAKECLI_CODEX_INPUT", "working")
        .env("FAKECLI_CONSOLE_KEYS", "1")
        .env("FAKECLI_KEYS", keys_file(&home, "codex"))
        .env("FAKECLI_MCP", &relay)
        .args(["start", "-d", "--name", "codex", "codex"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    home.started_agent(&stdout(&started));

    let body = "one\nrun: cargo test\n\nlast line, 📨";
    let sent = home.run_facade(&["send", "codex", body, "-w"]);
    assert_eq!(
        home.submitted_messages(),
        [format!("📨 Message m1 from command line\n{body} ")],
        "submitted once and whole; the send said {}{}",
        stdout(&sent),
        stderr(&sent)
    );
    assert!(sent.status.success(), "{}", stderr(&sent));

    // MSG-39. After the message's key records, each Escape must arrive without a following key.
    let file = keys_file(&home, "codex");
    let mut expected = std::fs::read(&file).unwrap();
    for attached in [false, true] {
        if attached {
            type_raw(&mut connect(&home), "codex", "\x1b");
        } else {
            home.run_facade_ok(&["type", "codex", "--key", "Esc"]);
        }
        expected.push(0x1b);
        assert!(
            wait_until(secs(30), || std::fs::read(&file).unwrap() == expected),
            "the console did not receive exactly one Escape (attached: {attached})"
        );
    }
}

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

/// Reports `SESSION` for the current run of `agent`, just as Muse Code's `session-start` hook does.
/// Further CLI output prompts the daemon to check the session file again.
fn report_session(home: &TestHome, agent: &str) {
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
    report_session(&home, &id);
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
    assert!(
        wait_until(secs(10), || home
            .agent_from_watch("muse")
            .is_some_and(|listed| listed["session"] == SESSION)),
        "the run's session is recorded"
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
