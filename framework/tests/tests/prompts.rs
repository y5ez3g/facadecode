//! An agent's first message, sent with its start: it is kept with the agent and goes in before other
//! messages once the CLI is ready. What its sender is told if it fails, including across daemon
//! restarts.

use facade_scenarios::messages::send_in_background;
use facade_scenarios::notices::{says_ended, says_not_delivered, typed_notices};
use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

/// Starts `boss`, a test CLI, and a Facade Framework server acting for it, as boss's CLI runs one. Returns
/// the server and boss's folder.
fn boss(home: &TestHome) -> (McpTestClient, String) {
    home.start_named_fake("boss", &[]);
    let cwd = home.listed_agent("boss").unwrap()["folder"]
        .as_str()
        .unwrap()
        .to_string();
    (McpTestClient::open(home, "a1"), cwd)
}

/// START-63: fill the target's slots, keep a person queued without a row, and refuse the model
/// before it can create a worktree or reserve an agent. A queued start uses the program chosen
/// before it entered the queue, even if another program with the same name appears earlier on
/// `PATH` while it waits.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses a smaller startup limit in the test daemon"
)]
fn a_full_start_queue_only_notifies_the_shell_request_and_refuses_mcp() {
    let home = TestHome::new("startup-slots");
    let git = |args: &[&str]| {
        home.command("git")
            .current_dir(&home.project)
            .args(args)
            .output()
            .unwrap()
    };
    let init = git(&["init", "--quiet"]);
    assert!(init.status.success(), "{}", stderr(&init));
    let commit = git(&[
        "-c",
        "user.name=Startup Test",
        "-c",
        "user.email=startup@example.invalid",
        "commit",
        "--allow-empty",
        "--quiet",
        "-m",
        "Initial commit",
    ]);
    assert!(commit.status.success(), "{}", stderr(&commit));
    home.start_facade_with(&[("FACADE_TEST_START_LIMIT", "2")]);
    let caller = home.start_named_fake("boss", &[("FAKECLI_STATUS", "1")]);
    let folder = home.project.to_str().unwrap();
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            home.agent_from_watch("boss")
                .is_some_and(|agent| agent["state"] == "idle")
        }),
        "the caller is ready and has released its startup slot: {:?}",
        home.agent_from_watch("boss")
    );
    let mut boss = McpTestClient::open(&home, &caller.id);
    let mut shell = connect(&home);
    let mut other = connect(&home);
    let args = |name: &str| {
        json!({
            "cli": "fake", "name": name, "folder": folder, "size": { "cols": 80, "rows": 24 },
            "env": { "FAKECLI_STATUS": "1", "FAKECLI_STATUS_DELAY_MS": "600000" },
        })
    };
    let started: Vec<_> = (0..2)
        .map(|slot| {
            shell.send(
                "call",
                json!({ "op": "agent.start", "args": args(&format!("using-slot-{slot}")) }),
            )
        })
        .collect();
    let mut holder = String::new();
    for id in started {
        let result = shell.wait_for_response(id, LOADED_TIMEOUT).unwrap();
        let agent = result["result"]["agent"]["reference"]["agent_id"]
            .as_str()
            .unwrap_or_else(|| panic!("a slot should start: {result}"));
        if holder.is_empty() {
            holder = agent.to_owned();
        }
    }
    let earlier = home.folder().join("earlier");
    let mut queued = args("queued-person");
    queued["env"]["PATH"] = json!(format!(
        "{}{PATH_SEPARATOR}{}",
        earlier.display(),
        home.test_path()
    ));
    let request = shell.send("call", json!({ "op": "agent.start", "args": queued }));
    let another_request = shell.send("call", json!({ "op": "agent.list", "args": {} }));
    assert!(
        wait_until(secs(5), || shell.start_notices()
            == [json!({ "id": request, "limit": 2 })]),
        "the connection's launch is told it is queued: {:?}",
        shell.start_notices()
    );
    let listed = shell
        .wait_for_response(another_request, LOADED_TIMEOUT)
        .unwrap();
    assert_eq!(listed["result"]["agents"].as_array().unwrap().len(), 3);
    assert!(other.call_ok("agent.list", json!({})).is_object());
    assert!(other.start_notices().is_empty());
    let refused = boss.call(
        "start_agent",
        json!({
            "cli": "fake", "name": "refused-model", "folder": folder, "worktree": "refused-start"
        }),
    );
    assert_eq!(refused["status"], "failure");
    assert_eq!(refused["reason"], "unavailable");
    assert_eq!(
        refused["message"],
        "This machine is already starting 2 agents. No agent was started.\nTry again after one of them finishes starting.",
        "{refused}"
    );
    assert!(home.listed_agent("refused-model").is_none());
    assert!(
        !git(&[
            "show-ref",
            "--verify",
            "--quiet",
            "refs/heads/refused-start"
        ])
        .status
        .success()
    );
    assert!(home.listed_agent("queued-person").is_none());
    install_program(&earlier, "facade-fakecli", &facade_scenarios::shell());
    home.run_facade_ok(&["stop", &holder]);
    let final_reply = shell.wait_for_response(request, LOADED_TIMEOUT).unwrap();
    assert_eq!(final_reply["result"]["agent"]["name"], "queued-person");
    assert_eq!(
        shell.start_notices(),
        [json!({ "id": request, "limit": 2 })]
    );
    let command = home.inspect_agent("queued-person")["launch_command"].to_string();
    assert!(command.contains("facade-fakecli"), "{command}");
    assert!(!command.contains("earlier"), "{command}");
}

/// The environment of a test CLI that draws its input box and shows no state, as one still starting.
const SILENT_START: [(&str, &str); 2] = [
    ("FAKECLI_STATUS", "1"),
    ("FAKECLI_STATUS_DELAY_MS", "600000"),
];

/// The machine part of the addresses Facade Framework gives in this test's home.
fn host(home: &TestHome) -> String {
    let listed = home.agent_list();
    listed["agents"][0]["address"]
        .as_str()
        .unwrap()
        .split_once('@')
        .expect("an agent address")
        .1
        .to_string()
}

/// The record of the agent named `name`, from the `agents` topic.
fn record(home: &TestHome, name: &str) -> Value {
    home.agents()
        .into_iter()
        .find(|agent| agent["name"] == name)
        .unwrap_or_else(|| panic!("no {name}: {:?}", home.agents()))
}

/// Starts `child`, a test CLI, in folder `path` from boss's server with `prompt`, and returns the
/// answer.
fn start_child(boss: &mut McpTestClient, path: &str, prompt: &str) -> Value {
    let started = boss.call(
        "start_agent",
        json!({ "name": "child", "cli": "fake", "folder": path, "prompt": prompt }),
    );
    assert_eq!(started["status"], "success", "{started}");
    started
}

/// The messages the test CLIs submitted, without the notices.
fn typed_messages(home: &TestHome) -> Vec<String> {
    home.submitted_messages()
        .into_iter()
        .filter(|text| text.starts_with("📨"))
        .collect()
}

/// Waits until the test CLIs submitted `text`.
fn wait_for_submission(home: &TestHome, text: &str) -> bool {
    wait_until(secs(40), || {
        home.submitted_messages()
            .iter()
            .any(|submitted| submitted == text)
    })
}

/// Message `number` as the store keeps it: who it is from and to, and its delivery's status, if it
/// is kept. Only for what no client can see: whether a message is kept before anyone reads it, and
/// that a notice nobody can receive was never written.
fn kept(home: &TestHome, number: u64) -> Option<(String, String, String)> {
    let connection = rusqlite::Connection::open(home.path.join("framework/facade.db")).ok()?;
    connection
        .query_row(
            "SELECT \"from\", \"to\", status FROM messages WHERE number = ?1",
            [number as i64],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .ok()
}

/// boss's prompt as the child's CLI takes it.
fn prompt(host: &str) -> String {
    format!("📨 Message m1 from boss (a1@{host})\nfix the bug")
}

/// Waits for the notice that `child` ended. It is the only one: the message that its creator sent it
/// is not reported too.
fn expect_only_its_end(home: &TestHome, child: &str) {
    assert!(
        wait_until(secs(40), || !typed_notices(home).is_empty()),
        "{:?}\n{}",
        home.submitted_messages(),
        home.daemon_log()
    );
    assert!(!wait_until(secs(2), || typed_notices(home).len() > 1));
    let told = typed_notices(home);
    assert!(told.len() == 1 && says_ended(&told[0], child), "{told:?}");
}

/// A first prompt goes to the new agent once, and its delivery is not reported.
#[test]
fn start_agent_s_prompt_goes_first_without_a_success_notice() {
    let home = TestHome::new("promptfirst");
    let (mut boss, here) = boss(&home);
    let host = host(&home);
    let started = start_child(&mut boss, &here, "fix the bug");
    assert_eq!(
        (&started["data"]["id"], &started["data"]["name"]),
        (&json!(format!("a2@{host}")), &json!("child")),
        "{started}"
    );
    assert!(wait_for_submission(&home, &prompt(&host)));
    // The second delivered message confirms that the typist has settled the prompt.
    let next = home.run_facade_ok(&["send", "child", "next", "-w"]);
    assert!(next.contains(&format!("Delivered m2@{host}")), "{next}");
    let read = boss.call("read_messages", json!({ "after": "m1" }));
    assert_eq!(read["status"], "success", "{read}");
    assert_eq!(read["data"]["messages"], json!([]), "{read}");
    assert_eq!(
        home.submitted_messages(),
        [
            prompt(&host),
            "📨 Message m2 from command line\nnext ".into()
        ]
    );
}

#[test]
fn a_child_reading_its_initial_prompt_settles_it_silently() {
    let home = TestHome::new("promptreadsits");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-prompt-delivery")]);
    let (mut boss, here) = boss(&home);
    start_child(&mut boss, &here, "fix the bug");
    home.wait_for_gate("before-prompt-delivery");
    let mut child = McpTestClient::open(&home, "a2");
    let read = child.call("read_messages", json!({}));
    let rows = read["data"]["messages"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{read}");
    assert_eq!(rows[0]["id"], "m1", "{read}");
    assert_eq!(rows[0]["text"], "fix the bug", "{read}");
    home.release_gate("before-prompt-delivery");

    home.run_facade_ok(&["send", "child", "after the read", "-w"]);
    let inbox = boss.call("read_messages", json!({ "last": 10 }));
    assert_eq!(inbox["data"]["messages"], json!([]), "{inbox}");
    assert_eq!(
        home.submitted_messages(),
        ["📨 Message m2 from command line\nafter the read "]
    );
}

/// A message sent to the new agent while its prompt waits for the tools goes after the prompt.
#[test]
fn a_message_sent_while_the_prompt_waits_goes_after_it() {
    let home = TestHome::new("promptbefore");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-prompt-delivery")]);
    let (mut boss, here) = boss(&home);
    let host = host(&home);
    start_child(&mut boss, &here, "fix the bug");
    home.wait_for_gate("before-prompt-delivery");
    let send = send_in_background(&home, &["child", "and then this", "-w"]);
    // The send answers only once the message is delivered, after the gate: the store alone shows
    // that it is kept while the prompt waits.
    assert!(
        wait_until(secs(10), || kept(&home, 2).is_some()),
        "the message is kept"
    );
    home.release_gate("before-prompt-delivery");
    let sent = send.wait_with_output().unwrap();
    assert!(sent.status.success(), "{}", stderr(&sent));
    let message = "📨 Message m2 from command line\nand then this ";
    assert!(
        wait_for_submission(&home, message),
        "{:?}",
        home.submitted_messages()
    );
    assert_eq!(
        home.submitted_messages(),
        [prompt(&host), message.to_string()]
    );
}

/// MSG-23, LIFE-31. The agent ends just before its first message is typed. Its creator is told once,
/// that the agent ended.
#[test]
fn a_first_message_cut_off_by_its_agent_s_end_is_reported_only_as_the_end() {
    let home = TestHome::new("promptended");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-prompt-delivery")]);
    let (mut boss, here) = boss(&home);
    let host = host(&home);
    start_child(&mut boss, &here, "fix the bug");
    home.wait_for_gate("before-prompt-delivery");
    home.run_facade_ok(&["stop", "child"]);
    home.wait_for_agent_end("child");
    home.release_gate("before-prompt-delivery");
    expect_only_its_end(&home, &format!("a2@{host}"));
    assert_eq!(
        typed_messages(&home),
        Vec::<String>::new(),
        "the prompt was never typed"
    );
}

/// MSG-23, LIFE-31. The same while the CLI still starts. A creator that stops the agent itself is told
/// nothing.
#[test]
fn an_agent_stopped_before_its_first_message_is_reported_unless_its_creator_stopped_it() {
    let home = TestHome::new("promptendedearly");
    // The child takes boss's environment, so its CLI shows no state. boss is told to show one and
    // takes the notice.
    home.start_named_fake("boss", &SILENT_START);
    submit(&home, "boss", "/fake status idle");
    let host = host(&home);
    let cwd = home.listed_agent("boss").unwrap()["folder"]
        .as_str()
        .unwrap()
        .to_string();
    let mut boss = McpTestClient::open(&home, "a1");
    let own = start_child(&mut boss, &cwd, "fix the bug");
    let stopped = boss.call("stop_agent", json!({ "agent": own["data"]["id"] }));
    assert_eq!(stopped["status"], "success", "{stopped}");
    home.wait_for_agent_end("child");
    assert!(
        wait_until(secs(10), || kept(&home, 1)
            .is_some_and(|(_, _, status)| status == "failure")),
        "{:?}",
        kept(&home, 1)
    );

    let other = start_child(&mut boss, &cwd, "fix the bug");
    let other = other["data"]["id"].as_str().unwrap();
    assert_eq!(other, format!("a3@{host}"));
    home.run_facade_ok(&["stop", other]);
    // Only the second end is reported.
    expect_only_its_end(&home, other);
    assert_eq!(
        typed_messages(&home),
        Vec::<String>::new(),
        "the prompt was never typed"
    );
}

/// MSG-23. A first message that fails while its agent runs on is reported as any message is, once, also
/// where the daemon ends before it types the notice.
#[test]
fn a_failed_first_message_is_reported_once_by_the_next_daemon() {
    let home = TestHome::new("promptfails");
    home.start_facade_with(&[
        (
            "FACADE_TEST_GATES",
            "before-prompt-delivery,before-notice-delivery",
        ),
        ("FACADE_TEST_DELIVERY_MS", "12000"),
    ]);
    let (mut boss, here) = boss(&home);
    let host = host(&home);
    start_child(&mut boss, &here, "fix the bug");
    home.wait_for_gate("before-prompt-delivery");
    home.run_facade_ok(&["type", "child", "a person's draft"]);
    assert!(wait_for_screen_text(&home, "child", "a person's draft"));
    home.release_gate("before-prompt-delivery");
    home.wait_for_gate("before-notice-delivery");
    assert!(home.submitted_messages().is_empty());
    crash(&home);
    assert!(
        wait_until(secs(40), || !home.submitted_messages().is_empty()),
        "{}",
        home.daemon_log()
    );
    assert!(!wait_until(secs(2), || home.submitted_messages().len() > 1));
    let told = home.submitted_messages();
    assert!(
        told.len() == 1
            && says_not_delivered(
                &told[0],
                &format!("m1@{host}"),
                &format!("child (a2@{host})")
            ),
        "{told:?}"
    );
    assert!(home.screen("child").contains("a person's draft"));
}

/// A guest: an MCP connection no managed agent's CLI made, with `env` added to its environment,
/// which the agents it starts take. It joins at its first tool call; returns it and its address.
fn guest(home: &TestHome, env: &[(&str, &str)]) -> (McpTestClient, String) {
    let mut command = home.command(&test_binaries().mcp);
    command
        .env("PATH", home.path_with_test_programs())
        .envs(env.iter().copied());
    let mut guest = McpTestClient::spawn(home, command);
    let roster = guest.call("list_agents", json!({}));
    let address = roster["data"]["agents"]
        .as_array()
        .and_then(|agents| agents.iter().find(|agent| agent["type"] == "guest"))
        .and_then(|agent| agent["id"].as_str())
        .unwrap_or_else(|| panic!("the connection is no guest: {roster}"))
        .to_string();
    (guest, address)
}

/// Starts `child` from the guest's server with `prompt`.
fn start_from_the_guest(home: &TestHome, guest: &mut McpTestClient, prompt: &str) {
    let started = guest.call(
        "start_agent",
        json!({ "name": "child", "cli": "fake", "folder": home.project, "prompt": prompt }),
    );
    assert_eq!(started["status"], "success", "{started}");
}

/// Whether the child's CLI took the guest's prompt, under the guest's address.
fn prompted_by(home: &TestHome, guest: &str) -> bool {
    let ending = format!(" ({guest})\nhello child");
    home.submitted_messages()
        .iter()
        .any(|text| text.starts_with("📨 Message m1 from ") && text.ends_with(&ending))
}

/// A successful first prompt leaves a guest's waiting read to time out.
#[test]
fn a_guest_s_successful_start_prompt_leaves_its_waiting_read_empty() {
    let home = TestHome::new("promptguest");
    let (mut guest, address) = guest(&home, &[]);
    let waiting = guest.send(
        "tools/call",
        json!({ "name": "read_messages", "arguments": { "timeout_seconds": 5 } }),
    );
    start_from_the_guest(&home, &mut guest, "hello child");
    assert!(
        wait_until(secs(40), || prompted_by(&home, &address)),
        "{:?}",
        home.submitted_messages()
    );
    home.run_facade_ok(&["send", "child", "after the prompt", "-w"]);
    let read = guest.tool_answer(waiting);
    assert_eq!(read["status"], "failure", "{read}");
    assert_eq!(read["reason"], "timeout", "{read}");
    let again = guest.call("read_messages", json!({}));
    assert_eq!(again["data"]["messages"], json!([]), "{again}");
    assert_eq!(
        typed_notices(&home),
        Vec::<String>::new(),
        "nothing is typed for a guest"
    );
}

/// A guest that left is told nothing about the agent it started. Nothing goes into its inbox, not even
/// while the inbox still goes.
#[test]
fn a_guest_that_left_gets_no_notice() {
    let home = TestHome::new("promptguestgoing");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-guest-inbox-removal")]);
    // The child takes the guest's environment, so its CLI shows no state, and its prompt is still
    // waiting when the guest ends.
    let (mut guest, address) = guest(&home, &SILENT_START);
    start_from_the_guest(&home, &mut guest, "hello child");
    assert_eq!(record(&home, "child")["state"], "starting");
    let (_, status) = guest.close(secs(20));
    assert!(status.success(), "{status:?}");
    home.wait_for_gate("before-guest-inbox-removal");
    home.run_facade_ok(&["stop", "child"]);
    // No client can read the guest's inbox: the store alone shows that the prompt failed and that no
    // notice followed.
    let dropped = "could not deliver a notice: the notice recipient is no longer listed";
    assert!(
        wait_until(secs(10), || home.daemon_log().contains(dropped)
            && kept(&home, 1).is_some_and(|(_, _, status)| status == "failure")),
        "{:?}\n{}",
        kept(&home, 1),
        home.daemon_log()
    );
    assert_eq!(kept(&home, 2), None);
    home.release_gate("before-guest-inbox-removal");
    assert!(
        wait_until(secs(10), || !home
            .list_table()
            .column("Reference")
            .contains(&address.as_str())),
        "the guest's end goes on"
    );
}

/// A pending guest prompt survives daemon replacement and stays silent when delivered.
#[test]
fn a_guest_s_start_prompt_that_outlives_its_daemon_is_silent_on_success() {
    let home = TestHome::new("promptguestrestart");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-prompt-delivery")]);
    let (mut guest, address) = guest(&home, &[]);
    start_from_the_guest(&home, &mut guest, "hello child");
    home.wait_for_gate("before-prompt-delivery");
    crash(&home);
    assert!(
        wait_until(secs(40), || prompted_by(&home, &address)),
        "{:?}\n{}",
        home.submitted_messages(),
        home.daemon_log()
    );
    home.run_facade_ok(&["send", "child", "after the prompt", "-w"]);
    let read = guest.call("read_messages", json!({}));
    assert_eq!(read["data"]["messages"], json!([]), "{read}");
}

/// A replacement daemon can recover a usable input without the CLI's bracketed paste mode.
/// The CLI still reads brackets, so it takes the first prompt as a single paste.
#[test]
fn a_recovered_multiline_prompt_is_bracketed_even_without_the_saved_mode() {
    let home = TestHome::new("promptrestartpaste");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-prompt-delivery")]);
    let (mut guest, address) = guest(&home, &[("FAKECLI_UNANNOUNCED_PASTE", "1")]);
    let body = "first line\n\nsecond line\nthird line";
    start_from_the_guest(&home, &mut guest, body);
    home.wait_for_gate("before-prompt-delivery");
    assert!(home.submitted_messages().is_empty());
    crash(&home);

    let ending = format!(" ({address})\n{body}");
    assert!(
        wait_until(secs(40), || !home.submitted_messages().is_empty()),
        "{}",
        home.daemon_log()
    );
    let prompts = home.submitted_messages();
    assert!(
        matches!(prompts.as_slice(), [prompt]
            if prompt.starts_with("📨 Message m1 from ") && prompt.ends_with(&ending)),
        "expected one complete prompt, got {prompts:?}"
    );
    home.run_facade_ok(&["send", "child", "next\nmessage", "-w"]);
    // The receipt and the CLI's submission log are written by separate processes.
    assert!(
        wait_until(LOADED_TIMEOUT, || home.submitted_messages().len() >= 2),
        "{}",
        home.daemon_log()
    );
    assert_eq!(
        home.submitted_messages(),
        [
            prompts[0].clone(),
            "📨 Message m2 from command line\nnext\nmessage ".into()
        ],
        "the recovered prompt and next message were each submitted once"
    );
}

/// MSG-16. A notice read before it is typed is delivered by the read, and never typed.
#[test]
fn a_notice_read_before_it_is_typed_is_never_typed() {
    let home = TestHome::new("promptread");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-notice-delivery")]);
    let (mut boss, here) = boss(&home);
    let host = host(&home);
    start_child(&mut boss, &here, "fix the bug");
    assert!(wait_for_submission(&home, &prompt(&host)));
    home.run_facade_ok(&["stop", "child"]);
    home.wait_for_gate("before-notice-delivery");
    let read = boss.call("read_messages", json!({}));
    let [row] = read["data"]["messages"].as_array().unwrap().as_slice() else {
        panic!("expected exactly one notice: {read}");
    };
    assert_eq!(
        (&row["id"], &row["from"]),
        (&json!("m2"), &json!("facade")),
        "{read}"
    );
    let text = row["text"].as_str().unwrap();
    assert!(says_ended(text, &format!("a2@{host}")), "{read}");
    home.release_gate("before-notice-delivery");
    std::thread::sleep(secs(3));
    assert_eq!(home.submitted_messages(), [prompt(&host)]);
}

/// A prompt pending before a daemon replacement is delivered once and success stays silent.
#[test]
fn a_prompt_still_to_type_outlives_its_daemon_and_succeeds_silently() {
    let home = TestHome::new("promptrestart");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-prompt-delivery")]);
    let (mut boss, here) = boss(&home);
    let host = host(&home);
    start_child(&mut boss, &here, "fix the bug");
    home.wait_for_gate("before-prompt-delivery");
    crash(&home);
    assert!(
        wait_for_submission(&home, &prompt(&host)),
        "{:?}\n{}",
        home.submitted_messages(),
        home.daemon_log()
    );
    home.run_facade_ok(&["send", "child", "after the prompt", "-w"]);
    let read = boss.call("read_messages", json!({}));
    assert_eq!(read["data"]["messages"], json!([]), "{read}");
    assert_eq!(
        home.submitted_messages(),
        [
            prompt(&host),
            "📨 Message m2 from command line\nafter the prompt ".into()
        ]
    );
}

/// A first message whose sender is removed before it goes in is still delivered.
#[test]
fn a_first_message_outlives_its_removed_sender() {
    let home = TestHome::new("promptorphan");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-prompt-delivery")]);
    let (mut boss, here) = boss(&home);
    let host = host(&home);
    start_child(&mut boss, &here, "fix the bug");
    home.wait_for_gate("before-prompt-delivery");
    drop(boss);
    home.run_facade_ok(&["stop", "boss"]);
    home.remove_agent("boss");
    home.release_gate("before-prompt-delivery");
    assert!(
        wait_for_submission(&home, &prompt(&host)),
        "{:?}",
        home.submitted_messages()
    );
    assert_eq!(home.submitted_messages(), [prompt(&host)]);
}

/// A start from a terminal caller sends the prompt from the command line. An inherited agent value in
/// the launch environment does not change the caller's identity: the agent has no creator, and nobody
/// is told that it ended.
#[test]
fn a_terminal_start_s_prompt_comes_from_the_command_line_and_nobody_is_told_of_its_end() {
    let home = TestHome::new("promptcli");
    home.start_named_fake("boss", &[]);
    let solo = home.start_with_prompt("solo", "fake", "from the person", &[]);
    assert!(solo["result"].is_object(), "{solo}");
    let person = "📨 Message m1 from command line\nfrom the person";
    assert!(
        wait_for_submission(&home, person),
        "{:?}",
        home.submitted_messages()
    );
    let child = home.start_with_prompt(
        "child",
        "fake",
        "from the boss's terminal",
        &[("FACADE_AGENT", "a1")],
    );
    assert!(child["result"].is_object(), "{child}");
    let boss = "📨 Message m2 from command line\nfrom the boss's terminal";
    assert!(
        wait_for_submission(&home, boss),
        "{:?}",
        home.submitted_messages()
    );
    home.run_facade_ok(&["stop", "child"]);
    home.wait_for_agent_end("child");
    std::thread::sleep(secs(2));
    assert_eq!(home.submitted_messages(), [person, boss]);
}
