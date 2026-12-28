//! Daemon protocol tests cover the handshake, methods, validation, line limits and bounded response
//! queues.
//!
//! These scenarios also cover command lines from other builds. A hook with an unknown event or
//! argument exits with status 0 so the CLI can continue. The `facade-mcp` relay forwards unknown
//! arguments and continues to serve requests.

use std::io::{ErrorKind, Write};
use std::process::{Command, Output, Stdio};

use facade_base::sockets::ClientSocket;
use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

fn hello_v1(wire: &mut DaemonTestClient) -> Value {
    let welcome = wire.request(
        "hello",
        json!({ "api_versions": [1], "build": "test", "kind": "terminal" }),
    );
    assert_eq!(welcome["result"]["api_version"], 1, "{welcome}");
    welcome
}

#[test]
fn hello_selects_api_version_and_advertises_the_session_catalog() {
    let home = TestHome::new("hello");
    home.start_fake("w1");

    let terminal_operations = [
        "agent.inspect",
        "agent.list",
        "agent.remove",
        "agent.rename",
        "agent.resume",
        "agent.resume_list",
        "agent.screen",
        "agent.send",
        "agent.start",
        "agent.stop",
        "agent.type",
        "attach.resize",
        "cli.list",
        "daemon.log",
        "daemon.status",
        "daemon.upgrade",
        "location.list",
        "machine.connect",
        "machine.list",
        "machine.remove",
        "machine.rename",
    ];
    for kind in ["terminal", "ide"] {
        let mut wire = DaemonTestClient::open(&home);
        let hello = json!({ "api_versions": [2, 1, 1], "build": "test", "kind": kind });
        let welcome = wire.request("hello", hello.clone());
        let result = &welcome["result"];
        assert_eq!(welcome["id"], 1, "{welcome}");
        assert_eq!(result["api_version"], 1, "{welcome}");
        assert_eq!(result["build"], facade_base::build::id(), "{welcome}");
        assert_eq!(result["agent_count"], 1, "{welcome}");
        assert!(result["machine_id"].is_string(), "{welcome}");
        assert!(
            result["pid"].is_number() && result["keeper"]["pid"].is_number(),
            "{welcome}"
        );
        assert!(
            result.get("protocol").is_none() && result.get("agents").is_none(),
            "{welcome}"
        );

        let mut operations: Vec<_> = result["ops"]
            .as_array()
            .unwrap()
            .iter()
            .map(|op| op.as_str().unwrap())
            .collect();
        operations.sort_unstable();
        let expected: Vec<_> = terminal_operations
            .iter()
            .copied()
            .filter(|op| kind == "terminal" || !matches!(*op, "daemon.upgrade" | "machine.connect"))
            .collect();
        assert_eq!(operations, expected, "{welcome}");
        let mut topics: Vec<_> = result["topics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|topic| topic.as_str().unwrap())
            .collect();
        topics.sort_unstable();
        let expected_topics: &[&str] = if kind == "terminal" {
            &["agents", "attach", "attach.shell", "machines"]
        } else {
            &["agents", "attach", "machines"]
        };
        assert_eq!(topics.as_slice(), expected_topics, "{welcome}");

        let duplicate = wire.request("hello", hello);
        assert_eq!(error_reason(&duplicate), "invalid_argument", "{duplicate}");
        assert!(wire.call_ok("agent.screen", json!({ "target": "w1" }))["text"].is_string());
    }
}

#[test]
fn invalid_offers_and_external_mcp_are_refused_before_admission() {
    let home = TestHome::new("versions");
    home.start_fake("w1");
    let mut hello = json!({ "build": "test", "kind": "terminal" });
    let mut absent = DaemonTestClient::open(&home);
    let response = absent.request("hello", hello.clone());
    assert_eq!(response["id"], 1, "{response}");
    assert_eq!(response["error"]["code"], -32602, "{response}");
    assert_eq!(error_reason(&response), "invalid_argument", "{response}");

    for offer in [
        json!([]),
        json!(null),
        json!([0]),
        json!([-1]),
        json!(["1"]),
        json!("1"),
    ] {
        let mut wire = DaemonTestClient::open(&home);
        hello["api_versions"] = offer;
        let rejected = wire.request("hello", hello.clone());
        assert_eq!(rejected["id"], 1, "{rejected}");
        assert_eq!(rejected["error"]["code"], -32602, "{rejected}");
        assert_eq!(error_reason(&rejected), "invalid_argument", "{rejected}");
        assert!(rejected.get("result").is_none(), "{rejected}");
    }

    let mut wire = DaemonTestClient::open(&home);
    hello["api_versions"] = json!([2]);
    let incompatible = wire.request("hello", hello.clone());
    assert_eq!(incompatible["id"], 1, "{incompatible}");
    assert_eq!(incompatible["error"]["code"], -32000, "{incompatible}");
    assert_eq!(
        error_reason(&incompatible),
        "protocol_incompatible",
        "{incompatible}"
    );
    assert_eq!(
        incompatible["error"]["data"]["details"]["supported_api_versions"],
        json!([1])
    );

    let mut external = DaemonTestClient::open(&home);
    let refused = external.request(
        "hello",
        json!({ "api_versions": [1], "build": "test", "kind": "mcp" }),
    );
    assert_eq!(refused["id"], 1, "{refused}");
    assert_eq!(error_reason(&refused), "refused", "{refused}");
}

#[test]
fn a_prerelease_range_offer_is_refused_and_the_keeper_keeps_the_live_process() {
    let home = TestHome::new("prerelease-refusal");
    let agent = home.start_fake("kept");
    let keeper = home.lock_record("keeper").expect("the keeper");
    let mut client = DaemonTestClient::open(&home);
    let refusal = client.hello_prerelease("terminal", [3, 3], json!({}));
    assert_eq!(refusal["error"]["code"], -32602, "{refusal}");
    assert_eq!(error_reason(&refusal), "invalid_argument", "{refusal}");
    assert_eq!(home.lock_record("keeper"), Some(keeper));
    assert!(alive(&agent.process));
    assert_eq!(home.agent_record(&agent.id).unwrap()["pid"], agent.pid);
}

#[test]
fn requests_require_hello_and_reject_unknown_methods_operations_and_topics() {
    let home = TestHome::new("tables");
    let agent = home.start_fake("w1");
    let mut wire = DaemonTestClient::open(&home);
    assert!(
        wire.call(
            "agent.stop",
            json!({ "selection": { "kind": "targets", "targets": ["w1"] } })
        )["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("hello"))
    );
    hello_v1(&mut wire);
    assert!(alive(&agent.process));
    assert_eq!(
        error_reason(&wire.call("agent.teleport", json!({}))),
        "invalid_argument"
    );
    assert_eq!(
        error_reason(&wire.request("watch", json!({ "topic": "weather", "args": {} }))),
        "invalid_argument"
    );
    let retired = wire.call("agent.start_preflight", json!({}));
    assert_eq!(retired["error"]["code"], -32602, "{retired}");
    let non_object = wire.call("agent.list", json!([]));
    assert_eq!(non_object["error"]["code"], -32602, "{non_object}");
    let unknown = wire.request("subscribe", json!({}));
    assert_eq!(unknown["error"]["code"], -32601, "{unknown}");
    assert!(
        unknown["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("hello, call, watch, unwatch, cancel")),
        "{unknown}"
    );
}

#[test]
fn a_start_with_no_cli_or_no_terminal_size_is_an_invalid_argument() {
    let home = TestHome::new("startargs");
    home.start_fake("w1");
    let mut wire = DaemonTestClient::open(&home);
    hello_v1(&mut wire);
    let cwd = home.project.to_string_lossy().into_owned();
    for args in [
        json!({ "folder": cwd, "size": { "cols": 80, "rows": 24 } }),
        json!({ "cli": "fake", "folder": cwd, "size": { "cols": 0, "rows": 24 } }),
        json!({ "cli": "fake", "folder": cwd }),
        json!({ "cli": "fake", "folder": cwd, "size": { "cols": 80, "rows": 24 }, "unknown_field": true }),
        json!({ "cli": "fake", "folder": cwd, "size": { "cols": 80, "rows": 24 }, "name": null }),
    ] {
        assert_eq!(
            error_reason(&wire.call("agent.start", args.clone())),
            "invalid_argument",
            "{args}"
        );
    }
    let listed = wire.call_ok("agent.list", json!({ "scope": { "kind": "local" } }));
    let agents = listed["agents"].as_array().unwrap();
    assert_eq!(
        agents.len(),
        1,
        "invalid starts must not add agents: {listed}"
    );
    assert_eq!(agents[0]["name"], "w1", "{listed}");
}

#[test]
fn calls_return_only_the_correlated_result_or_error() {
    let home = TestHome::new("callresponses");
    let agent = home.start_fake("w1");
    let mut wire = DaemonTestClient::open(&home);
    let welcome = hello_v1(&mut wire);
    let target = json!({ "machine_id": welcome["result"]["machine_id"], "agent_id": agent.id });
    let call = |wire: &mut DaemonTestClient, id, op, args| {
        wire.write(&json!({
            "jsonrpc": "2.0", "id": id, "method": "call", "params": { "op": op, "args": args },
        }));
        let response = wire
            .wait_for_response(id, LOADED_TIMEOUT)
            .expect("the call was answered");
        assert_eq!(response["jsonrpc"], "2.0", "{response}");
        assert_eq!(response["id"], id, "{response}");
        response
    };

    for (id, op, args) in [
        (41, "agent.stop", json!({ "selection": [&target] })),
        (72, "agent.teleport", json!({ "target": target })),
    ] {
        let invalid = call(&mut wire, id, op, args);
        assert_eq!(invalid["error"]["code"], -32602, "{invalid}");
        assert_eq!(error_reason(&invalid), "invalid_argument", "{invalid}");
        assert!(invalid.get("result").is_none(), "{invalid}");
    }
    let valid = call(&mut wire, 113, "agent.inspect", json!({ "target": target }));
    assert!(valid.get("error").is_none(), "{valid}");
    let current = &valid["result"]["agent"];
    assert_eq!(current["reference"], target, "{valid}");
    assert_eq!(current["pid"], agent.pid, "{valid}");
    assert_eq!(current["process"], "running", "{valid}");
    assert!(alive(&agent.process));
    assert_eq!(home.agents().len(), 1);
}

/// Malformed requests receive JSON-RPC errors with null IDs: -32700 for invalid JSON, -32600 for an
/// invalid request. Reading continues. Oversized lines receive an error and close the connection.
#[test]
fn malformed_requests_get_json_rpc_errors_and_oversized_lines_close_connection() {
    use std::io::{BufRead, Write};
    let home = TestHome::new("norequest");
    home.start_fake("w1");
    let mut stream = ClientSocket::connect(home.daemon_socket()).expect("the daemon's socket");
    stream.set_read_timeout(Some(secs(10))).unwrap();
    let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
    let mut response = || {
        let mut line = String::new();
        reader.read_line(&mut line).expect("expected a response");
        serde_json::from_str::<Value>(&line).expect("JSON")
    };
    stream.write_all(b"this is not json\n").unwrap();
    let parse = response();
    assert_eq!(
        (parse["id"].clone(), parse["error"]["code"].clone()),
        (Value::Null, json!(-32700)),
        "{parse}"
    );
    stream.write_all(b"{\"not\": \"a request\"}\n").unwrap();
    let invalid = response();
    assert_eq!(
        (invalid["id"].clone(), invalid["error"]["code"].clone()),
        (Value::Null, json!(-32600)),
        "{invalid}"
    );
    // A valid hello must work after malformed requests.
    stream
        .write_all(
            b"{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"hello\",\"params\":{\"api_versions\":[1],\
              \"build\":\"t\",\"kind\":\"terminal\"}}\n",
        )
        .unwrap();
    let hello = response();
    assert_eq!(hello["id"], 7, "{hello}");
    assert_eq!(hello["result"]["api_version"], 1, "{hello}");
    // Reject an unterminated line that exceeds the limit, then close the connection.
    let chunk = vec![b'a'; 1 << 20];
    for _ in 0..65 {
        if stream.write_all(&chunk).is_err() {
            break;
        }
    }
    let refused = response();
    assert_eq!(refused["id"], Value::Null, "{refused}");
    assert_eq!(
        refused["error"]["data"]["reason"], "capacity_exceeded",
        "{refused}"
    );
    let mut rest = String::new();
    assert_eq!(
        reader.read_line(&mut rest).unwrap_or(0),
        0,
        "the oversized-line connection must close: {rest}"
    );
}

/// A full response queue must backpressure the unread connection and leave another client usable.
#[test]
fn unread_responses_backpressure_the_connection() {
    let home = TestHome::new("outbox");
    home.start_facade_with(&[]);
    let mut wire = DaemonTestClient::open(&home);
    hello_v1(&mut wire);
    let started = wire.call_ok("agent.start", json!({
        "cli": home.shell_cli(), "name": "scrollback", "folder": home.project,
        "size": { "cols": 80, "rows": 24 },
        "args": ["-c", "seq 1 3000 | sed 's/$/ some text to fill the line up/'; echo DONE; sleep 60"],
    }));
    let agent = started["agent"]["address"]
        .as_str()
        .expect("the Shell agent address");
    assert!(wait_for_screen_text(&home, agent, "DONE"));
    let args = json!({ "target": agent, "lines": 2000 });
    let expected = wire.call_ok("agent.screen", args.clone());
    assert!(
        expected["text"]
            .as_str()
            .is_some_and(|text| text.len() > 50_000),
        "these responses must collectively exceed the outbox and its in-flight calls"
    );

    let mut stalled = ManualReadClient::open(&home);
    stalled.writer.set_write_timeout(Some(secs(5))).unwrap();
    let mut blocked = None;
    for id in 1..=300 {
        let call = json!({
            "jsonrpc": "2.0", "id": id, "method": "call",
            "params": { "op": "agent.screen", "args": args },
        });
        // Valid JSON padding fills the transport buffer even when the reader is backpressured.
        let mut line = call.to_string().into_bytes();
        line.resize(line.len() + 64 * 1024, b' ');
        line.push(b'\n');
        match stalled.writer.write_all(&line) {
            Ok(()) => {}
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                blocked = Some(id);
                break;
            }
            Err(error) => panic!("call {id} lost the test connection: {error}"),
        }
    }
    let blocked = blocked.expect("an unread client must stop admitting the flood of calls");
    assert!(
        wire.call("agent.screen", json!({ "target": agent, "lines": 1 }))["result"]["text"]
            .is_string()
    );
    let queued = stalled
        .read_message()
        .expect("a queued response is still readable");
    assert!(
        queued["id"]
            .as_u64()
            .is_some_and(|id| (1..blocked).contains(&id))
    );
    assert_eq!(queued["result"]["text"], expected["text"]);
}

/// The person's client reads the last log lines, oldest first, without message text. A managed
/// agent's tools do not expose the log.
#[test]
fn the_person_s_client_reads_the_daemon_s_log_and_an_agent_s_tool_is_refused() {
    let home = TestHome::new("daemonlog");
    let ada = home.start_named_fake("ada", &[]);
    home.run_facade_ok(&["send", "ada", "hello ada", "-w"]);
    let mut wire = DaemonTestClient::open(&home);
    hello_v1(&mut wire);
    let mut log = || {
        let read = wire.call("daemon.log", json!({}));
        read["result"]["lines"]
            .as_array()
            .unwrap_or_else(|| panic!("{read}"))
            .iter()
            .map(|line| line.as_str().unwrap().to_string())
            .collect::<Vec<String>>()
    };
    let lines = log();
    let at = |what: &str| lines.iter().position(|line| line.contains(what));
    let started = at(&format!("started #{}", ada.id));
    let sent = at(&format!("to #{}", ada.id));
    assert!(
        started.is_some() && sent.is_some() && started < sent,
        "the start, then the send: {lines:#?}"
    );
    assert!(at("hello ada").is_none(), "{lines:#?}");
    let mut managed = McpTestClient::open(&home, &ada.id);
    let refused = managed.call("daemon.log", json!({}));
    assert_eq!(refused["reason"], "unsupported", "{refused}");

    let mut relay = McpTestClient::relay_configured(&home, &ada.id);
    let catalog = relay.request("tools/list", json!({}));
    assert!(
        catalog["result"]["tools"]
            .as_array()
            .is_some_and(|tools| tools.iter().any(|tool| tool["name"] == "list_agents")),
        "{catalog}"
    );
    let roster = relay.call("list_agents", json!({}));
    assert_eq!(roster["status"], "success", "{roster}");

    // START-46, LIFE-12. Even if a second relay connects, the daemon logs the first connection and
    // the time the tools became ready only once each. It then logs who stopped the run.
    home.run_facade_ok(&["stop", "ada"]);
    let stopped = format!("#command_line stopped #{}", ada.id);
    assert!(wait_until(LOADED_TIMEOUT, || log()
        .iter()
        .any(|line| line.contains(&stopped))));
    let lines = log();
    let count = |what: &str| lines.iter().filter(|line| line.contains(what)).count();
    let connected = format!("#{}: its Facade server connected ", ada.id);
    let ready = format!("#{}: its Facade Framework tools were ready to use ", ada.id);
    assert_eq!((count(&connected), count(&ready)), (1, 1), "{lines:#?}");
    assert!(
        lines
            .iter()
            .any(|line| line.contains(&connected)
                && line.ends_with(" seconds after its CLI started")),
        "{lines:#?}"
    );
    assert_eq!(count(&stopped), 1, "{lines:#?}");
}

/// Runs `facade <words>` as a CLI runs a hook line, with a session-start event on standard input.
fn hook_line(home: &TestHome, words: &[&str]) -> Output {
    let mut command = home.command(&test_binaries().facade);
    let mut child = command
        .args(words)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let event =
        r#"{"hook_event_name":"SessionStart","session_id":"86da4482-2bae-4a45-b193-a5664c19826a"}"#;
    let _ = child.stdin.take().unwrap().write_all(event.as_bytes());
    child.wait_with_output().unwrap()
}

/// A hook line with an event or an argument this build does not know does nothing: it prints
/// nothing and exits 0, as a hook does whatever happens, and says why on standard error, where its
/// CLI keeps a hook's errors. Other commands still refuse what they do not know.
#[test]
fn a_hook_line_this_build_cannot_use_does_nothing_and_exits_0() {
    let home = TestHome::new("hooklines");
    let file = home.project.join("session");
    let file = file.to_str().unwrap();
    for (words, reason) in [
        (
            ["hook", "later-event", file].as_slice(),
            "InvalidSubcommand",
        ),
        (
            &["hook", "session-start", file, "--later"],
            "UnknownArgument",
        ),
    ] {
        let output = hook_line(&home, words);
        assert!(
            output.status.success() && output.stdout.is_empty(),
            "{words:?}: {output:?}"
        );
        let why = format!("ignored a hook this build cannot use: {reason}");
        assert!(
            stderr(&output).contains(&why),
            "{words:?}: {}",
            stderr(&output)
        );
    }
    assert!(
        !std::path::Path::new(file).exists(),
        "a line this build cannot use wrote the session"
    );
    assert!(
        !socket_exists(&home.daemon_socket()) && !socket_exists(&home.keeper_socket()),
        "a hook line started Facade Framework"
    );
    let typo = home.run_facade(&["lsit"]);
    assert_eq!(typo.status.code(), Some(2), "{typo:?}");
}

/// An unrecognized argument leaves the managed hooks idle. The Antigravity instructions hook
/// still returns the empty JSON object its caller needs.
#[test]
fn every_cli_s_hook_lines_do_nothing_where_this_build_does_not_know_them() {
    let home = TestHome::new("clilines");
    let file = home.project.join("session");
    let file = file.to_str().unwrap();
    let lines = [
        (["hook", "session-start", file, "--later"], ""),
        (["hook", "title", file, "--later"], ""),
        (["hook", "instructions", "muse", "--later"], ""),
        (["hook", "instructions", "agy", "--later"], "{}\n"),
        (["hook", "approve", "muse", "--later"], ""),
    ];
    for (words, answer) in lines {
        let output = hook_line(&home, &words);
        assert!(
            output.status.success() && output.stdout == answer.as_bytes(),
            "{words:?}: {output:?}"
        );
        assert!(
            stderr(&output).contains("ignored a hook this build cannot use: UnknownArgument"),
            "{words:?}: {}",
            stderr(&output)
        );
    }
    assert!(
        !std::path::Path::new(file).exists(),
        "a line this build cannot use wrote the session"
    );
    assert!(
        !socket_exists(&home.daemon_socket()) && !socket_exists(&home.keeper_socket()),
        "a hook line started Facade Framework"
    );
}

/// Runs a relay with an additional word, asks for its tools, and returns its answers and exit.
fn server_line(mut command: Command) -> (Vec<Value>, Output) {
    command
        .arg("--later")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let lines = [
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": { "name": "test", "version": "1" },
            },
        }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    ];
    let input: String = lines.iter().map(|line| format!("{line}\n")).collect();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let answers = stdout(&output)
        .lines()
        .map(|line| facade_scenarios::serde_json::from_str(line).unwrap())
        .collect();
    (answers, output)
}

/// facade-mcp passes on the words of its line this build does not know, and the daemon serves as
/// the rest says: a run's server with its credential, and a Guest's server without one.
#[test]
fn sec_18_facade_mcp_serves_a_line_with_words_this_build_does_not_know() {
    let home = TestHome::new("serverlines");
    let agent = home.start_fake("w1");
    let run =
        facade_kernel::interface::session::run_folder(&home.path.join("framework/runs"), &agent.id)
            .unwrap();
    let config: Value =
        facade_scenarios::serde_json::from_slice(&std::fs::read(run.join("mcp.json")).unwrap())
            .unwrap();
    let managed = mcp_command(&config, &home.path, |program| home.command(program)).unwrap();
    for (kind, command) in [
        ("managed", managed),
        ("guest", home.command(&test_binaries().mcp)),
    ] {
        let (answers, output) = server_line(command);
        assert!(output.status.success(), "{kind}: {output:?}");
        assert_eq!(
            answers.len(),
            2,
            "{kind}: initialized sends no reply: {answers:?}"
        );
        let initialized = answers
            .iter()
            .find(|answer| answer["id"] == 1)
            .unwrap_or_else(|| panic!("{kind}: missing initialize reply: {answers:?}"));
        assert_eq!(initialized["jsonrpc"], "2.0", "{initialized}");
        assert_eq!(
            initialized["result"]["protocolVersion"], "2025-06-18",
            "{initialized}"
        );
        let listed = answers
            .iter()
            .find(|answer| answer["id"] == 2)
            .unwrap_or_else(|| panic!("{kind}: missing tools/list reply: {answers:?}"));
        assert_eq!(listed["jsonrpc"], "2.0", "{listed}");
        assert!(
            listed["result"]["tools"]
                .as_array()
                .is_some_and(|tools| !tools.is_empty()),
            "{kind}: {listed}"
        );
    }
}

/// SEC-14, SEC-21, SEC-22, SEC-43: the owner-only daemon pipe sees the credential only in the
/// hello arguments. An absent, unexpanded or malformed token never opens that pipe.
#[cfg(windows)]
#[test]
fn sec_21_43_the_windows_shared_relay_clears_the_token_before_hello() {
    use facade_base::sockets::DaemonListener;
    use tokio::io::{AsyncBufReadExt, BufReader};

    let home = TestHome::new("relay-credential-environment");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        tokio::time::timeout(secs(15), async {
            let mut listener = DaemonListener::bind(&home.daemon_socket()).unwrap();
            let command = || {
                let mut relay = tokio::process::Command::from(home.command(&test_binaries().mcp));
                relay
                    .arg("--run-credential-from-env")
                    .env_remove("FACADE_RUN_TOKEN")
                    .stdin(Stdio::piped())
                    .kill_on_drop(true);
                relay
            };
            let upper = "A".repeat(64);
            for token in [None, Some("${FACADE_RUN_TOKEN}"), Some(upper.as_str())] {
                let mut relay = command();
                if let Some(token) = token {
                    relay.env("FACADE_RUN_TOKEN", token);
                }
                let child = relay
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap();
                let output = child.wait_with_output().await.unwrap();
                assert_eq!(output.status.code(), Some(1));
                assert!(output.stdout.is_empty() && output.stderr.is_empty());
            }
            let token = "0123456789abcdef".repeat(4);
            let mut relay = command().env("FACADE_RUN_TOKEN", &token).spawn().unwrap();
            let connection = listener.accept().await.unwrap();
            assert_eq!(connection.peer_pid(), relay.id());
            let mut line = String::new();
            BufReader::new(connection)
                .read_line(&mut line)
                .await
                .unwrap();
            let hello: Value = facade_scenarios::serde_json::from_str(&line).unwrap();
            let arguments = &hello["params"]["args"];
            assert_eq!(arguments, &json!(["--run-credential", token]));
            let environment = hello["params"]["env"].as_object().unwrap();
            assert!(
                !environment
                    .keys()
                    .any(|key| key.eq_ignore_ascii_case("FACADE_RUN_TOKEN"))
            );
            relay.kill().await.unwrap();
        })
        .await
        .unwrap();
    });
}
