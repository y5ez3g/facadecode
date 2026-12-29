//! How the `facade-mcp` relay identifies the run it serves and handles pending calls when its
//! connection to the daemon is replaced.

#[cfg(unix)]
use std::io::Write;
use std::process::Stdio;

use facade_base::sockets::{DaemonListener, ServerSocket};
use facade_scenarios::messages::*;
use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufStream};

#[cfg(unix)]
#[test]
fn mcp_4_sec_25_a_native_relay_binds_only_to_the_cli_that_is_its_exact_parent() {
    native_relay_reconnects(true);
}

/// Keeps the CLI open while a new daemon migrates the store from version 8, which had no relay
/// bindings. The daemon refuses calls from the reconnecting relay. Reloading the MCP server in the
/// CLI restores access for the same agent.
#[cfg(unix)]
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the test gates of debug builds")]
fn mcp_6_sec_25_a_reconnecting_native_relay_needs_a_saved_binding_to_make_calls() {
    native_relay_reconnects(false);
}

#[cfg(unix)]
fn native_relay_reconnects(binding_is_saved: bool) {
    use std::os::unix::fs::MetadataExt;

    let home = TestHome::new("mcp-native-parent");
    let database = home.path.join("framework/facade.db");
    let startup_gate = "after-daemon-lock";
    if !binding_is_saved {
        home.fault(&format!("release-{startup_gate}"), "");
        home.start_facade_with(&[("FACADE_TEST_GATES", startup_gate)]);
    }
    let relay = &test_binaries().mcp;
    let native = install_script(
        home.folder(),
        "qoder-fixture",
        r#"#!/bin/sh
set -eu
test -n "$FACADE_AGENT"
list_agents() {
    printf '{"jsonrpc":"2.0","id":%s,"method":"tools/call","params":{"name":"list_agents","arguments":{}}}\n' "$2" >&3
    IFS= read -r result <&4
    printf '%s\n' "$result" >"$QA_PROBE/$1.tmp"
    mv "$QA_PROBE/$1.tmp" "$QA_PROBE/$1.json"
}
probe() {
    name=$1
    request="$QA_PROBE/$name.in"
    response="$QA_PROBE/$name.out"
    mkfifo "$request" "$response"
    "$QA_RELAY" <"$request" >"$response" &
    printf '%s\n' "$!" >"$QA_PROBE/$name.pid"
    exec 3>"$request" 4<"$response"
    printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"qoder-fixture","version":"1"}}}' >&3
    IFS= read -r initialized <&4
    printf '%s\n' '{"jsonrpc":"2.0","method":"notifications/initialized"}' >&3
    printf '%s\n' '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}' >&3
    IFS= read -r catalog <&4
    list_agents "$name" 3
}
if [ "${1:-}" = --nested-probe ]; then
    probe nested
    sleep 300
    exit
fi
while [ ! -f "$QA_PROBE/listed" ]; do sleep 0.05; done
probe native
"$0" --nested-probe 3>&- 4<&- &
while [ ! -f "$QA_PROBE/reconnect" ]; do sleep 0.05; done
list_agents after-reconnect 4
while [ ! -f "$QA_PROBE/reconnect-again" ] && [ ! -f "$QA_PROBE/reload" ]; do sleep 0.05; done
if [ -f "$QA_PROBE/reload" ]; then probe reloaded; else list_agents after-crash 5; fi
sleep 120
"#,
    );
    std::fs::write(
        home.path.join("facade.json"),
        json!({"yolo":true,"clis":{"qoder":{"type":"qoder","program":native}}}).to_string(),
    )
    .unwrap();
    let source = json!({"mcpServers": {
        "facade": {"command":relay},
        "other": {"command":"unrelated-server"}
    }});
    let config = home.project.join(".mcp.json");
    std::fs::write(&config, source.to_string()).unwrap();
    let started = home
        .command(&test_binaries().facade)
        .env("QA_PROBE", home.folder())
        .env("QA_RELAY", relay)
        .args(["start", "-d", "--name", "native-run", "qoder"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    std::fs::write(home.folder().join("listed"), "").unwrap();

    let answer = |name| {
        let output = home.folder().join(format!("{name}.json"));
        assert!(
            wait_until(LOADED_TIMEOUT, || output.is_file()),
            "{name}\n{}\n{}",
            home.daemon_log(),
            home.screen("native-run"),
        );
        let frame: Value =
            facade_scenarios::serde_json::from_slice(&std::fs::read(output).unwrap()).unwrap();
        frame["result"]["structuredContent"].clone()
    };
    let read = |name| {
        let result = answer(name);
        assert_eq!(result["status"], "success", "{result}");
        result
    };
    let native = read("native");
    let nested = read("nested");
    let kinds = |result: &Value| {
        let mut kinds = result["data"]["agents"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["type"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        kinds.sort();
        kinds
    };
    assert_eq!(kinds(&native), ["managed"]);
    assert_eq!(kinds(&nested), ["guest", "managed"]);
    assert!(wait_until(LOADED_TIMEOUT, || home
        .agent_from_watch("native-run")
        .is_some_and(|agent| agent["tools_state"] == "available")));
    assert_eq!(std::fs::read_to_string(config).unwrap(), source.to_string());

    // SEC-14: the socket selecting this home is reachable only through its owner's directory.
    let socket = home.daemon_socket();
    let directory = std::fs::metadata(socket.parent().unwrap()).unwrap();
    assert_eq!(directory.mode() & 0o777, 0o700);
    assert_eq!(
        directory.uid(),
        std::fs::metadata(&home.path).unwrap().uid()
    );

    let keeper = home.lock_record("keeper");
    let cli_pid = home.agent_from_watch("native-run").unwrap()["pid"]
        .as_i64()
        .unwrap() as i32;
    let cli = process_identity(cli_pid);
    let relay_of = |probe: &str| {
        let pid = std::fs::read_to_string(home.folder().join(format!("{probe}.pid"))).unwrap();
        process_identity(pid.trim().parse().unwrap())
    };
    let relay = relay_of("native");
    let check_binding = |relay: &facade_base::process::ProcessIdentity| {
        let db = rusqlite::Connection::open(&database).unwrap();
        let kept: (String, u32, String) = db
            .query_row(
                "SELECT agent_id, cli_pid, cli_birth FROM native_relay_bindings
             WHERE relay_pid = ?1 AND relay_birth = ?2",
                rusqlite::params![relay.pid, relay.birth],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(kept, ("a1".into(), cli.pid, cli.birth.clone()));
    };
    check_binding(&relay);

    if !binding_is_saved {
        for marker in ["reached", "release"] {
            std::fs::remove_file(home.path.join(format!("framework/{marker}-{startup_gate}")))
                .unwrap();
        }
    }
    let old = home.kill_daemon();
    if !binding_is_saved {
        // The replacement daemon pauses here so the test can restore the version 8 schema before
        // the daemon opens the store.
        home.wait_for_gate(startup_gate);
        let db = rusqlite::Connection::open(&database).unwrap();
        let version: i64 = db
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(
            version, 10,
            "the SQL below reverses only migrations 9 and 10. Update it for each new schema version."
        );
        db.execute_batch(
            "DROP TABLE native_relay_bindings;
             ALTER TABLE machine DROP COLUMN legacy_relay_scope;
             ALTER TABLE machine DROP COLUMN legacy_relay_cutoff;
             ALTER TABLE messages DROP COLUMN seen;
             PRAGMA user_version = 8;",
        )
        .unwrap();
        drop(db);
        home.release_gate(startup_gate);
    }
    home.wait_for_daemon_after(old, LOADED_TIMEOUT)
        .expect("a replacement daemon");

    let check_refusal = |refused: &Value| {
        assert_eq!(refused["reason"], "refused", "{refused}");
        assert_eq!(
            refused["message"],
            "request refused because Facade Framework no longer recognizes this MCP connection. \
             Reload the Facade Framework MCP server in your CLI. Or run 'facade stop AGENT' and \
             then 'facade resume -d AGENT'"
        );
    };
    // SEC-25: a same-user peer that names the exact run in its hello cannot prove its ancestry.
    let refuse_impostor = || {
        let mut impostor = DaemonTestClient::open(&home);
        let hello = impostor.request(
            "hello",
            json!({
                "relay": 1, "args": [], "env": {"FACADE_AGENT": "a1"},
                "cwd": home.project, "reconnect": true,
            }),
        );
        assert_eq!(hello["result"]["relay"], 1, "{hello}");
        let reply = impostor.request(
            "tools/call",
            json!({"name": "list_agents", "arguments": {}}),
        );
        assert_eq!(reply["result"]["isError"], true, "{reply}");
        let refused = &reply["result"]["structuredContent"];
        check_refusal(refused);
        assert_eq!(
            facade_scenarios::serde_json::from_str::<Value>(
                reply["result"]["content"][0]["text"].as_str().unwrap()
            )
            .unwrap(),
            *refused,
        );
    };
    refuse_impostor();
    std::fs::write(home.folder().join("reconnect"), "").unwrap();
    if !binding_is_saved {
        check_refusal(&answer("after-reconnect"));
        // Only the nested CLI joins as a Guest. After a reload, the new relay binds to the original
        // managed run.
        std::fs::write(home.folder().join("reload"), "").unwrap();
        assert_eq!(kinds(&read("reloaded")), ["guest", "managed"]);
        check_binding(&relay_of("reloaded"));
        assert_eq!(process_identity(cli_pid), cli);
        return;
    }
    assert_eq!(kinds(&read("after-reconnect")), ["guest", "managed"]);
    check_binding(&relay);

    let old = home.kill_daemon();
    home.wait_for_daemon_after(old, LOADED_TIMEOUT)
        .expect("a daemon after the crash");
    std::fs::write(home.folder().join("reconnect-again"), "").unwrap();
    assert_eq!(kinds(&read("after-crash")), ["guest", "managed"]);
    check_binding(&relay);
    assert_eq!(home.lock_record("keeper"), keeper);
    assert_eq!(process_identity(cli_pid), cli);
    assert!(alive(&relay));
}

/// START-4. A relay without a credential asks for instructions before its agent is listed. The
/// daemon waits until it lists the agent, then replies with the agent's instructions and address.
#[cfg(unix)]
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the test gates of debug builds")]
fn start_4_a_native_relay_that_connects_before_its_agent_is_listed_acts_for_it() {
    let home = TestHome::new("mcp-native-early");
    let [gate, connected] = ["after-start-record", "before-relay-hello"];
    home.start_facade_with(&[("FACADE_TEST_GATES", &format!("{gate},{connected}"))]);
    let native = install_script(
        home.folder(),
        "qoder-fixture",
        r#"#!/bin/sh
set -eu
mkfifo "$QA_PROBE/input" "$QA_PROBE/output"
"$QA_RELAY" <"$QA_PROBE/input" >"$QA_PROBE/output" &
exec 3>"$QA_PROBE/input" 4<"$QA_PROBE/output"
request() {
    printf '%s\n' "$2" >&3
    : >"$QA_PROBE/$1.asked"
    IFS= read -r response <&4
    printf '%s\n' "$response" >"$QA_PROBE/$1.tmp"
    mv "$QA_PROBE/$1.tmp" "$QA_PROBE/$1.json"
}
request instructions '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"qoder-fixture","version":"1"}}}'
request agents '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_agents","arguments":{}}}'
sleep 60
"#,
    );
    std::fs::write(
        home.path.join("facade.json"),
        json!({"yolo":true,"clis":{"qoder":{"type":"qoder","program":native}}}).to_string(),
    )
    .unwrap();
    let mut start = home
        .command(&test_binaries().facade)
        .env("QA_PROBE", home.folder())
        .env("QA_RELAY", &test_binaries().mcp)
        .args(["start", "-d", "--name", "early", "qoder"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    home.wait_for_gate(gate);
    let probe = |name: &str| home.folder().join(name);
    assert!(wait_until(LOADED_TIMEOUT, || probe("instructions.asked").exists()));
    // Wait until the daemon has received the relay's `hello` request.
    home.wait_for_gate(connected);
    home.release_gate(connected);
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(
        !probe("instructions.json").exists(),
        "answered before the agent was listed: {}",
        std::fs::read_to_string(probe("instructions.json")).unwrap()
    );
    home.release_gate(gate);
    assert!(start.wait().unwrap().success());

    let read = |name: &str| {
        let answer = probe(name);
        assert!(wait_until(LOADED_TIMEOUT, || answer.is_file()), "{name}");
        facade_scenarios::serde_json::from_slice::<Value>(&std::fs::read(answer).unwrap()).unwrap()
    };
    let agent = home.listed_agent("early").unwrap();
    let address = format!("Your address is {}.", agent["address"].as_str().unwrap());
    let instructions = read("instructions.json")["result"]["instructions"].clone();
    assert!(
        instructions
            .as_str()
            .is_some_and(|text| text.contains(&address)),
        "{address}\n{instructions}"
    );
    let listed = read("agents.json");
    let agents = listed["result"]["structuredContent"]["data"]["agents"]
        .as_array()
        .unwrap_or_else(|| panic!("{listed}"));
    assert_eq!(agents.len(), 1, "{listed}");
    assert_eq!(agents[0]["type"], "managed", "{listed}");
}

/// START-4. While a run is starting, the daemon answers two relays that belong to no run without
/// waiting for it. One runs inside another run and has already made its first request. The other
/// runs outside Facade Framework and connects only now.
#[cfg(unix)]
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the test gates of debug builds")]
fn start_4_only_the_first_request_of_a_relay_below_the_keeper_waits_for_starting_runs() {
    let home = TestHome::new("mcp-guest-later-start");
    let gate = "after-start-record";
    // The first run passes the gate.
    home.fault(&format!("release-{gate}"), "");
    home.start_facade_with(&[("FACADE_TEST_GATES", gate)]);
    let native = install_script(
        home.folder(),
        "qoder-fixture",
        r#"#!/bin/sh
set -eu
if [ "${1:-}" != --nested ]; then
    "$0" --nested &
    sleep 120
    exit
fi
mkfifo "$QA_PROBE/input" "$QA_PROBE/output"
"$QA_RELAY" <"$QA_PROBE/input" >"$QA_PROBE/output" &
exec 3>"$QA_PROBE/input" 4<"$QA_PROBE/output"
request() {
    printf '%s\n' "$2" >&3
    IFS= read -r response <&4
    printf '%s\n' "$response" >"$QA_PROBE/$1.tmp"
    mv "$QA_PROBE/$1.tmp" "$QA_PROBE/$1.json"
}
request instructions '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"qoder-fixture","version":"1"}}}'
while [ ! -f "$QA_PROBE/later-starts" ]; do sleep 0.05; done
request catalog '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}'
request agents '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_agents","arguments":{}}}'
sleep 120
"#,
    );
    std::fs::write(
        home.path.join("facade.json"),
        json!({"yolo":true,"clis":{"qoder":{"type":"qoder","program":native}}}).to_string(),
    )
    .unwrap();
    let probe = |name: &str| home.folder().join(name);
    let start = |name: &str, cli: &str| {
        let mut command = home.command(&test_binaries().facade);
        command
            .env("QA_PROBE", home.folder())
            .env("QA_RELAY", &test_binaries().mcp)
            .env("PATH", home.path_with_test_programs())
            .args(["start", "-d", "--name", name, cli])
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        command.spawn().unwrap()
    };
    assert!(start("outer", "qoder").wait().unwrap().success());
    let first = probe("instructions.json");
    assert!(wait_until(LOADED_TIMEOUT, || first.is_file()));

    // The next run stays at the gate.
    for marker in ["release", "reached"] {
        std::fs::remove_file(home.path.join(format!("framework/{marker}-{gate}"))).unwrap();
    }
    let mut later = start("later", "fake");
    home.wait_for_gate(gate);
    // The gate stays closed, so any wait for this run would last the full 10 seconds.
    let check_unwaited = |relay: &str, asked: std::time::Instant| {
        let took = asked.elapsed();
        assert!(
            took < std::time::Duration::from_secs(10),
            "the {relay} relay waited {took:?}"
        );
    };
    let asked = std::time::Instant::now();
    std::fs::write(probe("later-starts"), "").unwrap();
    let answer = probe("agents.json");
    assert!(wait_until(LOADED_TIMEOUT, || answer.is_file()));
    check_unwaited("nested", asked);
    let nested: Value =
        facade_scenarios::serde_json::from_slice(&std::fs::read(answer).unwrap()).unwrap();
    let nested = &nested["result"]["structuredContent"];
    let asked = std::time::Instant::now();
    let outside = McpTestClient::open_guest(&home, "claude", &[]).call("list_agents", json!({}));
    check_unwaited("outside", asked);
    for (listed, types) in [
        (nested, &["guest", "managed"][..]),
        (&outside, &["guest", "guest", "managed"][..]),
    ] {
        let agents = listed["data"]["agents"].as_array().unwrap();
        let mut found: Vec<_> = agents.iter().map(|agent| &agent["type"]).collect();
        found.sort_by_key(|kind| kind.as_str());
        assert_eq!(found, types, "{listed}");
    }
    home.release_gate(gate);
    assert!(later.wait().unwrap().success());
}

#[cfg(unix)]
#[test]
fn sec_25_a_native_relay_waits_for_session_evidence_and_the_catalog_can_establish_its_run() {
    let home = TestHome::new("mcp-native-session");
    let relay = &test_binaries().mcp;
    let native = install_script(
        home.folder(),
        "codex-fixture",
        r#"#!/bin/sh
set -eu
test -n "$FACADE_AGENT"
while [ ! -f "$QA_PROBE/listed" ]; do sleep 0.05; done
mkfifo "$QA_PROBE/input" "$QA_PROBE/output"
"$QA_RELAY" <"$QA_PROBE/input" >"$QA_PROBE/output" &
exec 3>"$QA_PROBE/input" 4<"$QA_PROBE/output"
request() {
    printf '%s\n' "$2" >&3
    IFS= read -r response <&4
    printf '%s\n' "$response" >"$QA_PROBE/$1.tmp"
    mv "$QA_PROBE/$1.tmp" "$QA_PROBE/$1.json"
}
request initial '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"codex-fixture","version":"1"}}}'
request awaiting '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_agents","arguments":{}}}'
# Keep writing to the terminal so the daemon checks for the session reported by the test.
while [ ! -f "$QA_PROBE/session-ready" ]; do echo; sleep 0.05; done
request catalog "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\",\"params\":{\"_meta\":{\"sessionId\":\"$QA_SESSION\"}}}"
while [ ! -f "$QA_PROBE/catalog-checked" ]; do sleep 0.05; done
request mismatch '{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"list_agents","arguments":{}}}'
request proven "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{\"name\":\"list_agents\",\"arguments\":{},\"_meta\":{\"sessionId\":\"$QA_SESSION\"}}}"
sleep 60
"#,
    );
    std::fs::write(
        home.path.join("facade.json"),
        json!({"yolo":true,"clis":{"codex":{"type":"codex","program":native}}}).to_string(),
    )
    .unwrap();
    let session = "a1a1a1a1-b2b2-4333-8444-c5c5c5c5c5c5";
    let started = home
        .command(&test_binaries().facade)
        .env("QA_PROBE", home.folder())
        .env("QA_RELAY", relay)
        .env("QA_SESSION", session)
        .args(["start", "-d", "--name", "native-session", "codex"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    std::fs::write(home.folder().join("listed"), "").unwrap();
    let read = |name| {
        let output = home.folder().join(format!("{name}.json"));
        assert!(wait_until(LOADED_TIMEOUT, || output.is_file()), "{name}");
        facade_scenarios::serde_json::from_slice::<Value>(&std::fs::read(output).unwrap()).unwrap()
    };
    assert!(read("initial")["result"]["serverInfo"].is_object());
    assert_eq!(
        read("awaiting")["result"]["structuredContent"]["reason"],
        "refused"
    );

    let report = std::fs::read_dir(home.path.join("framework/runs/a1"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("session");
    let mut hook = home
        .command(&test_binaries().facade)
        .args(["hook", "session-start"])
        .arg(report)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    write!(
        hook.stdin.take().unwrap(),
        "{}",
        json!({"hook_event_name":"SessionStart","session_id":session})
    )
    .unwrap();
    assert!(hook.wait().unwrap().success());
    assert!(wait_until(LOADED_TIMEOUT, || home
        .run_facade_ok(&["status", "native-session"])
        .contains(session)));
    std::fs::write(home.folder().join("session-ready"), "").unwrap();

    assert!(read("catalog")["result"]["tools"].is_array());
    assert!(wait_until(LOADED_TIMEOUT, || home
        .agent_from_watch("native-session")
        .is_some_and(|agent| agent["tools_state"] == "available")));
    std::fs::write(home.folder().join("catalog-checked"), "").unwrap();

    assert_eq!(
        read("mismatch")["result"]["structuredContent"]["reason"],
        "refused"
    );
    let proved = read("proven");
    let agents = proved["result"]["structuredContent"]["data"]["agents"]
        .as_array()
        .unwrap();
    assert_eq!(agents.len(), 1, "{proved}");
    assert_eq!(agents[0]["type"], "managed");
}

#[test]
fn mcp_7_a_relay_replay_past_its_first_deadline_answers_only_an_existing_receipt() {
    let home = TestHome::new("relay-original-deadline");
    let from = home.start_named_fake("from", &[]);
    let to = home.start_named_fake("to", &[]);
    type_draft(&home, &to.id, "hold delivery");
    let mut relay = McpTestClient::relay_configured(&home, &from.id);
    let launch = |relay: &mut McpTestClient, id: u64, at: u64, replay: &str, text: &str| {
        relay.write(
            &json!({
                "relay_request": { "first_line_ns": at, "replay": replay, "cancelled": false },
                "request": { "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
                    "name": "send_message", "arguments": { "to": to.address, "text": text },
                } },
            })
            .to_string(),
        );
        relay.tool_answer(id)
    };
    let now = facade_base::process::monotonic_now();
    let past = now.saturating_sub(31_000_000_000);
    let refused = launch(&mut relay, 90, past, "planned", "past deadline");
    assert_eq!(refused["reason"], "timeout", "{refused}");
    let original = launch(&mut relay, 91, now, "first", "saved before deadline");
    assert_eq!(original["status"], "success", "{original}");
    // The same business ID uses the retained receipt even when the caller's deadline elapsed.
    let mut reconnect = McpTestClient::relay_configured(&home, &from.id);
    let repeated = launch(&mut reconnect, 91, past, "planned", "saved before deadline");
    assert_eq!(repeated["status"], "success", "{repeated}");
    assert_eq!(original["data"]["id"], repeated["data"]["id"]);
    let mut recipient = McpTestClient::open_configured(&home, &to.id);
    let page = recipient.call("read_messages", json!({}));
    assert_eq!(
        page["data"]["messages"].as_array().unwrap().len(),
        1,
        "{page}"
    );
    assert_eq!(page["data"]["messages"][0]["text"], "saved before deadline");
}

#[test]
fn mcp_7_term_16_a_relay_replay_past_its_first_deadline_writes_no_keys() {
    let home = TestHome::new("relay-key-deadline");
    let keys = home.project.join("keys");
    let from = home.start_named_fake("from", &[]);
    let to = home.start_named_fake("to", &[("FAKECLI_KEYS", keys.to_str().unwrap())]);
    let mut relay = McpTestClient::relay_configured(&home, &from.id);
    let now = facade_base::process::monotonic_now();
    let press = |relay: &mut McpTestClient, id: u64, at: u64, key: &str| {
        relay.write(
            &json!({
                "relay_request": { "first_line_ns": at, "replay": "planned", "cancelled": false },
                "request": { "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
                    "name": "press_keys", "arguments": { "agent": to.address, "keys": [key] },
                } },
            })
            .to_string(),
        );
        relay.tool_answer(id)
    };
    let late = press(&mut relay, 90, now.saturating_sub(31_000_000_000), "X");
    let within = press(&mut relay, 91, now, "Y");
    assert_eq!(within["status"], "success", "{within}");
    assert!(wait_until(secs(10), || std::fs::read(&keys)
        .is_ok_and(|data| data.contains(&b'Y'))));
    assert_eq!(std::fs::read(keys).unwrap(), b"Y");
    assert_eq!(late["reason"], "timeout", "{late}");
}

#[test]
fn a_batch_cancellation_is_carried_on_the_first_replay() {
    check_replayed_batch_cancellation(false);
}

#[cfg(windows)]
#[test]
fn a_batch_that_spans_ready_input_chunks_cancels_before_the_first_replay() {
    check_replayed_batch_cancellation(true);
}

async fn read(stream: &mut BufStream<ServerSocket>) -> Value {
    let mut line = String::new();
    assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
    facade_scenarios::serde_json::from_str(&line).unwrap()
}

async fn write(stream: &mut BufStream<ServerSocket>, line: Value) {
    stream
        .write_all(format!("{line}\n").as_bytes())
        .await
        .unwrap();
    stream.flush().await.unwrap();
}

async fn accept(listener: &mut DaemonListener, reconnect: bool) -> BufStream<ServerSocket> {
    let mut stream = BufStream::new(listener.accept().await.unwrap());
    let hello = read(&mut stream).await;
    assert_eq!(hello["params"]["reconnect"], reconnect);
    stream
}

fn relay_accepted() -> Value {
    json!({"jsonrpc":"2.0","id":1,"result":{"relay":1,"request_context":true}})
}

/// An upgrade can begin just after a relay connects. One read then takes both the answer to its hello
/// and `closing`.
#[test]
fn a_relay_answers_closing_that_arrives_with_the_answer_to_its_hello() {
    let endpoint = TestHome::new("relay-early-closing");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut listener = DaemonListener::bind(&endpoint.daemon_socket()).unwrap();
        let mut relay = tokio::process::Command::from(endpoint.command(&test_binaries().mcp));
        let mut relay = relay
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut old = accept(&mut listener, false).await;
        let closing = json!({"jsonrpc":"2.0","method":"closing","params":{"build":"next"}});
        old.write_all(format!("{}\n{closing}\n", relay_accepted()).as_bytes())
            .await
            .unwrap();
        old.flush().await.unwrap();
        let answer = tokio::time::timeout(secs(10), read(&mut old))
            .await
            .expect("the relay answers `closing`");
        assert_eq!(answer["method"], "closing");
        relay.kill().await.unwrap();
    });
}

fn check_replayed_batch_cancellation(split: bool) {
    let home = TestHome::new("relay-cancelled-recipient");
    let sender = home.start_named_fake("sender", &[]);
    let worker = home.start_named_fake("worker", &[]);
    let endpoint = TestHome::new("relay-batch-closing");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let text = "an unsaved and cancelled replay";
    let request = json!({
        "jsonrpc":"2.0", "id":"send", "method":"tools/call",
        "params":{"name":"send_message","arguments":{"to":worker.address,"text":text}},
    });
    let batch = json!([
        {"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"send"}},
        {"jsonrpc":"2.0","id":42,"method":"tools/list", "params":{
            "padding":" ".repeat(if split { 96 * 1024 } else { 0 })
        }}
    ]);
    let padding = json!({"jsonrpc":"2.0","method":"notifications/initialized",
        "params":{"padding":" ".repeat(256 * 1024)}});
    let input = format!("{batch}\n{padding}\n");
    let phase = std::cell::Cell::new("open the listener");
    let replay = runtime.block_on(async {
        tokio::time::timeout(secs(15), async {
            let mut listener = DaemonListener::bind(&endpoint.daemon_socket()).unwrap();
            let mut relay = tokio::process::Command::from(endpoint.command(&test_binaries().mcp));
            let mut relay = relay
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let mut cli = relay.stdin.take().unwrap();
            phase.set("take the first hello");
            let mut old = accept(&mut listener, false).await;
            write(&mut old, relay_accepted()).await;
            phase.set("take the first request");
            cli.write_all(format!("{request}\n").as_bytes())
                .await
                .unwrap();
            assert_eq!(read(&mut old).await["request"], request);
            write(
                &mut old,
                json!({"jsonrpc":"2.0","method":"closing","params":{"build":"next"}}),
            )
            .await;
            phase.set("take the closing acknowledgement");
            assert_eq!(read(&mut old).await["method"], "closing");
            if !split {
                // Filling the pipe lets the stdin reader take the batch before disconnect.
                phase.set("send the batch while closing");
                cli.write_all(input.as_bytes()).await.unwrap();
                cli.flush().await.unwrap();
            }
            drop(old);
            phase.set("take the reconnect hello");
            let mut next = accept(&mut listener, true).await;
            if split {
                // The Windows stdin thread queues multiple chunks while hello blocks replay.
                // The trailing padding forces the complete batch through the pipe first.
                phase.set("queue all chunks before accepting the reconnect");
                cli.write_all(input.as_bytes()).await.unwrap();
                cli.flush().await.unwrap();
            }
            write(&mut next, relay_accepted()).await;
            phase.set("take the replay");
            let replay = read(&mut next).await;
            assert_eq!(replay["request"], request);
            assert_eq!(replay["relay_request"]["replay"], "planned");
            assert_eq!(read(&mut next).await, batch);
            relay.kill().await.unwrap();
            replay
        })
        .await
        .unwrap_or_else(|_| panic!("timed out while the fixture tried to {}", phase.get()))
    });
    assert_eq!(replay["relay_request"]["cancelled"], true, "{replay}");

    let mut recipient = McpTestClient::relay_configured(&home, &sender.id);
    recipient.write(&replay.to_string());
    let cancelled = recipient
        .wait_for_frame(secs(8), |frame| frame["id"] == "send")
        .expect("the cancelled replay was answered");
    assert_eq!(cancelled["error"]["code"], -32800, "{cancelled}");
    recipient.write(&batch.to_string());
    let refused = recipient
        .wait_for_frame(secs(8), |frame| frame["error"]["code"] == -32600)
        .expect("the daemon still refuses batches");
    assert!(refused["id"].is_null());
    let db = rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT COUNT(*) FROM messages WHERE text = ?1",
            [text],
            |row| row.get::<_, u32>(0)
        )
        .unwrap(),
        0
    );
}

/// Over a relay connection, a `send_message` its client cancels while its message waits is
/// withdrawn, and answered all the same, so that every request has one answer: MCP has the client
/// ignore it.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the test gate of debug builds")]
fn mcp_15_msg_21_a_send_cancelled_over_a_relay_connection_leaves_no_message() {
    let home = TestHome::new("relaycancel");
    home.start_facade_with(&[("FACADE_TEST_GATES", "mcp-before-send")]);
    let keys = home.project.join("worker-keys");
    let worker = home.start_named_fake("worker", &[("FAKECLI_KEYS", keys.to_str().unwrap())]);
    let boss = home.start_named_fake("boss", &[]);
    type_draft(&home, "worker", "my draft");
    let before = std::fs::read(&keys).unwrap();
    let text = "never paste this relay cancellation";
    let mut boss = McpTestClient::relay_configured(&home, &boss.id);
    let held = boss.send(
        "tools/call",
        json!({
            "name": "send_message",
            "arguments": { "to": worker.address, "text": text },
        }),
    );
    let store = rusqlite::Connection::open_with_flags(
        home.path.join("framework/facade.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    store.busy_timeout(secs(5)).unwrap();
    home.wait_for_gate("mcp-before-send");
    let cancel = json!({
        "jsonrpc": "2.0", "method": "notifications/cancelled",
        "params": { "requestId": held, "reason": "changed my mind" },
    });
    boss.write(&cancel.to_string());
    assert!(boss.request("ping", json!({})).get("result").is_some());
    home.release_gate("mcp-before-send");
    let answered = boss
        .answer(held, secs(10))
        .expect("the cancelled call's answer");
    assert_eq!(
        answered["error"],
        json!({ "code": -32800, "message": "The client cancelled this call; nothing was sent" }),
        "{answered}"
    );
    let inbox = McpTestClient::open_configured(&home, &worker.id)
        .call("read_messages", json!({ "last": 10 }));
    assert_eq!(inbox["status"], "success", "{inbox}");
    assert_eq!(inbox["data"]["messages"], json!([]), "{inbox}");
    assert!(home.screen(&worker.address).contains("❯ my draft"));
    assert_eq!(std::fs::read(&keys).unwrap(), before);
    home.erase_typed(&worker.address, "my draft");
    let after = "delivery after the relay cancellation";
    let sent = boss.call(
        "send_message",
        json!({ "to": worker.address, "text": after }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    assert!(
        wait_until(secs(10), || home
            .submitted_messages()
            .iter()
            .any(|message| message.contains(after))),
        "the test CLI logged the next submission"
    );
    assert!(!String::from_utf8_lossy(&std::fs::read(keys).unwrap()).contains(text));
    assert!(
        !store
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM messages WHERE text = ?1)",
                [text],
                |row| row.get::<_, bool>(0)
            )
            .unwrap()
    );
}

/// A line of 1 MiB goes through the relay each way, and the connection goes on: a request whose
/// method is that long, which the daemon's answer names in full, then a ping.
#[test]
fn a_line_of_a_mebibyte_goes_through_the_relay_each_way() {
    let home = TestHome::new("relaymib");
    home.start_named_fake("ada", &[]);
    let mut ada = McpTestClient::open(&home, "a1");
    let method = "x".repeat(1 << 20);
    let long = ada.send(&method, json!({}));
    let answered = ada
        .answer(long, secs(30))
        .expect("the long line is answered");
    assert_eq!(answered["error"]["code"], -32601);
    assert!(
        answered["error"]["message"]
            .as_str()
            .is_some_and(|message| message.len() > 1 << 20),
        "the answer names the method in full"
    );
    assert_eq!(ada.request("ping", json!({}))["result"], json!({}));
}
