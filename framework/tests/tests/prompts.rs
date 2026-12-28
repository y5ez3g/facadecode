//! Start prompts and Facade Framework's results: a prompt kept with its agent and answered pending, delivered
//! before other messages once the CLI's tools settle, and the result owed on failure, including
//! across daemon restarts.

#[cfg(unix)]
use std::process::Stdio;

use facade_scenarios::messages::send_in_background;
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
            home.agent_from_watch("boss").is_some_and(|agent| {
                agent["state"] == "idle" && agent["tools_state"] == "available"
            })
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
            "env": { "FAKECLI_MCP_DELAY_MS": "120000" },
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

/// START-63 and ENG-9: an old Shell can complete its pending call on a daemon with the queue.
#[cfg(unix)]
#[test]
#[ignore = "requires the 0.0.3 facade program in FACADE_TEST_RELEASE_003"]
fn an_old_shell_finishes_a_start_queued_by_the_current_daemon() {
    let old = std::env::var_os("FACADE_TEST_RELEASE_003").expect("FACADE_TEST_RELEASE_003");
    let home = TestHome::new("startup-old-shell");
    let programs = test_binaries();
    let candidate = home.folder().join("candidate");
    std::fs::create_dir_all(&candidate).unwrap();
    let facade = candidate.join("facade");
    copy_executable(&programs.facade, &facade);
    install_program(&candidate, "facade-mcp", &programs.mcp);
    // Keep the workspace version so its Shell can fill and release the slot on this daemon.
    // A dated build also ranks ahead of the published build if their versions match.
    let build = format!(
        "{}+framework.2000000000.a6a6a6a6",
        env!("CARGO_PKG_VERSION")
    );
    std::fs::write(candidate.join("facade.test-build"), format!("{build}\n")).unwrap();
    let daemon = home
        .command(facade)
        .env("FACADE_TEST_START_LIMIT", "1")
        .args(["daemon", "--detach"])
        .output()
        .unwrap();
    assert!(daemon.status.success(), "{}", stderr(&daemon));
    let daemon_identity = || {
        let hello = home
            .hello_result()
            .expect("the candidate daemon answers hello");
        let pid = hello["pid"].as_u64().expect("the daemon PID");
        let build = hello["build"].as_str().expect("the daemon build");
        (pid, build.to_owned())
    };
    let initial_daemon = daemon_identity();
    assert_eq!(initial_daemon.1, build);
    let holder = home.start_named_fake("holder", &[("FAKECLI_MCP_DELAY_MS", "120000")]);
    assert_eq!(
        daemon_identity(),
        initial_daemon,
        "filling the slot replaced the daemon"
    );
    let mut shell = home
        .command(old)
        .args(["start", "-d", "-n", "older-shell", "fake"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(shell.try_wait().unwrap().is_none());
    assert!(home.listed_agent("older-shell").is_none());
    home.run_facade_ok(&["stop", &holder.id]);
    let answer = shell.wait_with_output().unwrap();
    assert!(answer.status.success(), "{}", stderr(&answer));
    assert!(stdout(&answer).starts_with("Started older-shell "));
    assert!(!stderr(&answer).contains("Waiting to start"));
    assert_eq!(
        daemon_identity(),
        initial_daemon,
        "the old Shell finished on a different daemon"
    );
}

/// START-63 and ENG-9: the current Shell honors an older daemon's ordinary start reply.
#[cfg(unix)]
#[test]
#[ignore = "requires the 0.0.3 facade program in FACADE_TEST_RELEASE_003"]
fn a_current_starting_client_works_when_the_daemon_has_no_progress_method() {
    use facade_base::api_v1::daemon::AgentStart;
    use facade_base::api_v1::daemon_client::DaemonClient;

    let old = std::env::var_os("FACADE_TEST_RELEASE_003").expect("FACADE_TEST_RELEASE_003");
    let home = TestHome::new("startup-old-daemon");
    home.add_custom_cli("fixture", &shell());
    let daemon = home
        .command(old)
        .args(["daemon", "--detach"])
        .output()
        .unwrap();
    assert!(daemon.status.success(), "{}", stderr(&daemon));
    let mut client = DaemonClient::connect(
        &home.daemon_socket(),
        std::time::Instant::now() + LOADED_TIMEOUT,
        &mut |_| true,
    )
    .unwrap()
    .unwrap();
    assert!(client.hello_result.build.contains("05c12ec94"));
    let args = facade_scenarios::serde_json::from_value(json!({
        "cli": "fixture", "folder": home.project, "name": "new-client", "size": { "cols": 80, "rows": 24 },
        "args": ["-c", "read line"], "request_id": "current-client-without-start-queued"
    }))
    .unwrap();
    let started = client
        .call_reporting_start::<AgentStart>(args, |_| panic!("the prior daemon has no queue"))
        .unwrap();
    assert_eq!(started.agent.name, "new-client");
}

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

/// What the test CLIs submitted that starts with `start`: a message's 📨 or a result's 🔔.
fn submitted(home: &TestHome, start: &str) -> Vec<String> {
    home.submitted_messages()
        .into_iter()
        .filter(|text| text.starts_with(start))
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
/// that a result nobody can receive was never written.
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

/// The delivery facts in the result of a prompt the child ended before receiving.
fn ended_result_prefix(host: &str) -> String {
    format!(
        "🔔 Facade (cannot reply) · child (a2@{host}) has started.\nIts Facade Framework tools are \
         unavailable: its CLI ended.\nYour prompt m1@{host} could not be delivered. Nothing was \
         entered in the terminal.\na2@{host} ended before the message was delivered."
    )
}

fn wait_for_ended_result(home: &TestHome, host: &str) -> bool {
    let prefix = ended_result_prefix(host);
    wait_until(secs(40), || {
        home.submitted_messages()
            .iter()
            .any(|text| text.starts_with(&prefix))
    })
}

/// A first prompt goes to the new agent once. Successful settlement leaves the reserved result
/// number unused in the caller's inbox and terminal.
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
    assert!(started["data"].get("result_message").is_none(), "{started}");
    assert!(wait_for_submission(&home, &prompt(&host)));
    // The second delivered message confirms that the typist has settled the prompt.
    let next = home.run_facade_ok(&["send", "child", "next", "-w"]);
    assert!(next.contains(&format!("Delivered m3@{host}")), "{next}");
    let read = boss.call("read_messages", json!({ "after": "m1" }));
    assert_eq!(read["status"], "success", "{read}");
    assert_eq!(read["data"]["messages"], json!([]), "{read}");
    assert_eq!(
        home.submitted_messages(),
        [
            prompt(&host),
            "📨 Message m3 from command line\nnext ".into()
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
        ["📨 Message m3 from command line\nafter the read "]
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
        wait_until(secs(10), || kept(&home, 3).is_some()),
        "the message is kept"
    );
    home.release_gate("before-prompt-delivery");
    let sent = send.wait_with_output().unwrap();
    assert!(sent.status.success(), "{}", stderr(&sent));
    let message = "📨 Message m3 from command line\nand then this ";
    assert!(
        wait_for_submission(&home, message),
        "{:?}",
        home.submitted_messages()
    );
    assert_eq!(submitted(&home, "📨"), [prompt(&host), message.to_string()]);
    assert_eq!(submitted(&home, "🔔"), Vec::<String>::new());
}

/// A prompt whose agent ends before it is delivered fails as ended, nothing typed, and its result
/// says so, its tools too.
#[test]
fn a_prompt_whose_agent_ends_first_gets_a_result_saying_so() {
    let home = TestHome::new("promptended");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-prompt-delivery")]);
    let (mut boss, here) = boss(&home);
    let host = host(&home);
    start_child(&mut boss, &here, "fix the bug");
    home.wait_for_gate("before-prompt-delivery");
    home.run_facade_ok(&["stop", "child"]);
    home.wait_for_agent_end("child");
    home.release_gate("before-prompt-delivery");
    assert!(
        wait_for_ended_result(&home, &host),
        "{:?}",
        home.submitted_messages()
    );
    assert_eq!(
        submitted(&home, "📨"),
        Vec::<String>::new(),
        "the prompt was never typed"
    );
}

/// A prompt whose agent ends while its tools still connect fails as ended too, not at a deadline it
/// never had, and its result says so.
#[test]
fn a_prompt_whose_agent_ends_before_its_tools_settle_fails_as_ended() {
    let home = TestHome::new("promptendedearly");
    // The child takes boss's environment, so its CLI starts its Facade Framework server a minute after its
    // own start.
    home.start_named_fake("boss", &[("FAKECLI_MCP_DELAY_MS", "60000")]);
    let host = host(&home);
    let cwd = home.listed_agent("boss").unwrap()["folder"]
        .as_str()
        .unwrap()
        .to_string();
    let mut boss = McpTestClient::open(&home, "a1");
    start_child(&mut boss, &cwd, "fix the bug");
    assert_eq!(record(&home, "child")["tools_state"], "connecting");
    home.run_facade_ok(&["stop", "child"]);
    assert!(
        wait_for_ended_result(&home, &host),
        "{:?}",
        home.submitted_messages()
    );
    assert_eq!(
        submitted(&home, "📨"),
        Vec::<String>::new(),
        "the prompt was never typed"
    );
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
        submitted(&home, "🔔"),
        Vec::<String>::new(),
        "nothing is typed for a guest"
    );
}

/// A guest that ends before its start's prompt is settled is owed nothing more, as an agent that
/// went: no result is written.
#[test]
fn a_guest_that_ends_before_its_start_s_prompt_is_settled_gets_no_result() {
    let home = TestHome::new("promptguestgone");
    // The child takes the guest's environment, so its Facade Framework server starts a minute after it, and
    // its prompt is still waiting when the guest ends.
    let (mut guest, _) = guest(&home, &[("FAKECLI_MCP_DELAY_MS", "60000")]);
    start_from_the_guest(&home, &mut guest, "hello child");
    assert_eq!(record(&home, "child")["tools_state"], "connecting");
    let (_, status) = guest.close(secs(20));
    assert!(status.success(), "{status:?}");
    home.run_facade_ok(&["stop", "child"]);
    // With the guest gone, no client can read its inbox: the store alone shows that the prompt was
    // settled and that no result was written.
    assert!(
        wait_until(secs(10), || kept(&home, 1)
            .is_some_and(|(_, _, status)| status == "failure")),
        "{:?}",
        kept(&home, 1)
    );
    // The prompt's settlement and its result are written in one transaction.
    assert_eq!(kept(&home, 2), None, "no result for a guest that went");
}

/// A guest's end says it ended before its inbox goes: a prompt settled in between owes it nothing
/// more, so no result goes into an inbox that is going.
#[test]
fn a_prompt_settled_while_a_guest_s_inbox_goes_writes_it_no_result() {
    let home = TestHome::new("promptguestgoing");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-guest-inbox-removal")]);
    let (mut guest, address) = guest(&home, &[("FAKECLI_MCP_DELAY_MS", "60000")]);
    start_from_the_guest(&home, &mut guest, "hello child");
    assert_eq!(record(&home, "child")["tools_state"], "connecting");
    let (_, status) = guest.close(secs(20));
    assert!(status.success(), "{status:?}");
    home.wait_for_gate("before-guest-inbox-removal");
    home.run_facade_ok(&["stop", "child"]);
    // The guest is going and no client can read its inbox: the store alone shows that the prompt
    // was settled and that no result was written.
    assert!(
        wait_until(secs(10), || kept(&home, 1)
            .is_some_and(|(_, _, status)| status == "failure")),
        "{:?}",
        kept(&home, 1)
    );
    assert_eq!(
        kept(&home, 2),
        None,
        "no result for a guest whose inbox is going"
    );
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
            "📨 Message m3 from command line\nnext\nmessage ".into()
        ],
        "the recovered prompt and next message were each submitted once"
    );
}

/// A failure result read before it is typed is delivered by the read, with its facts, and never
/// typed.
#[test]
fn a_failure_result_read_before_it_is_typed_is_never_typed() {
    let home = TestHome::new("promptread");
    home.start_facade_with(&[(
        "FACADE_TEST_GATES",
        "before-prompt-delivery,before-result-delivery",
    )]);
    let (mut boss, here) = boss(&home);
    let host = host(&home);
    start_child(&mut boss, &here, "fix the bug");
    home.wait_for_gate("before-prompt-delivery");
    home.run_facade_ok(&["stop", "child"]);
    home.wait_for_agent_end("child");
    home.release_gate("before-prompt-delivery");
    home.wait_for_gate("before-result-delivery");
    let read = boss.call("read_messages", json!({}));
    let [row] = read["data"]["messages"].as_array().unwrap().as_slice() else {
        panic!("expected exactly one start result: {read}");
    };
    assert_eq!(
        (&row["id"], &row["from"]),
        (&json!("m2"), &json!("facade")),
        "{read}"
    );
    let text = row["text"].as_str().unwrap();
    assert!(text.contains(&format!("m1@{host}")), "{read}");
    assert!(text.contains("Nothing was entered"), "{read}");
    assert!(text.contains("no recorded session to resume"), "{read}");
    assert!(
        text.contains("Use `read_screen` to inspect its terminal before starting a new agent"),
        "{read}"
    );
    home.release_gate("before-result-delivery");
    std::thread::sleep(secs(3));
    assert_eq!(
        home.submitted_messages(),
        Vec::<String>::new(),
        "the result is never typed"
    );
}

/// A prompt pending before a daemon replacement is delivered once and success stays silent.
#[test]
fn a_prompt_waiting_for_the_tools_outlives_its_daemon_and_succeeds_silently() {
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
            "📨 Message m3 from command line\nafter the prompt ".into()
        ]
    );
}

/// A failure result committed before daemon replacement is typed once by the next daemon.
#[test]
fn a_failure_result_its_daemon_did_not_type_is_typed_once_by_the_next() {
    let home = TestHome::new("resultrestart");
    home.start_facade_with(&[(
        "FACADE_TEST_GATES",
        "before-prompt-delivery,before-result-delivery",
    )]);
    let (mut boss, here) = boss(&home);
    let host = host(&home);
    start_child(&mut boss, &here, "fix the bug");
    home.wait_for_gate("before-prompt-delivery");
    home.run_facade_ok(&["stop", "child"]);
    home.wait_for_agent_end("child");
    home.release_gate("before-prompt-delivery");
    home.wait_for_gate("before-result-delivery");
    assert!(home.submitted_messages().is_empty());
    crash(&home);
    assert!(
        wait_for_ended_result(&home, &host),
        "{:?}\n{}",
        home.submitted_messages(),
        home.daemon_log()
    );
    std::thread::sleep(secs(2));
    let messages = home.submitted_messages();
    assert_eq!(messages.len(), 1, "one failure result: {messages:?}");
    assert!(
        messages[0].starts_with(&ended_result_prefix(&host)),
        "{messages:?}"
    );
}

/// A caller removed before its prompt is settled gets no result: the prompt is still delivered, no
/// result is kept, and the number taken for it goes unused.
#[test]
fn a_caller_removed_before_its_result_gets_none() {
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
    assert_eq!(
        home.run_facade_ok(&["send", "child", "next", "-w"]).trim(),
        format!(
            "Delivered m3@{host} to child ({}).",
            record(&home, "child")["address"].as_str().unwrap()
        )
    );
    // The caller is gone and no client can read its inbox: the store alone shows that the number
    // taken for the result holds no message.
    assert_eq!(kept(&home, 2), None, "no result");
    assert_eq!(submitted(&home, "🔔"), Vec::<String>::new());
}

/// A start from a terminal caller sends the prompt from the command line and owes no result.
/// An inherited agent value in the launch environment does not change the caller's identity.
#[test]
fn a_terminal_start_s_prompt_comes_from_the_command_line_and_owes_no_result() {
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
    std::thread::sleep(secs(2));
    assert_eq!(submitted(&home, "📨"), [person, boss]);
    assert_eq!(
        submitted(&home, "🔔"),
        Vec::<String>::new(),
        "no result for a prompt from the command line"
    );
    let host = host(&home);
    assert_eq!(
        home.run_facade_ok(&["send", "child", "next", "-w"]).trim(),
        format!(
            "Delivered m3@{host} to child ({}).",
            record(&home, "child")["address"].as_str().unwrap()
        ),
        "no number was taken for a result"
    );
}
