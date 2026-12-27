//! `facade-mcp`, run as an agent's CLI runs it: its tools against a real daemon, the result
//! envelope, and its own start and end.

use std::io::Write;
use std::process::Stdio;

use facade_scenarios::messages::*;
use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

#[test]
fn mcp_5_11_msg_1_mcp_sends_acknowledge_the_inbox_and_reject_removed_arguments() {
    let home = TestHome::new("mcp-admission");
    let sender = home.start_named_fake("sender", &[]);
    let recipient = home.start_named_fake("recipient", &[]);
    type_draft(&home, &recipient.id, "hold delivery");
    let mut sender_mcp = McpTestClient::open_configured(&home, &sender.id);
    let mut recipient_mcp = McpTestClient::open_configured(&home, &recipient.id);

    for arguments in [
        json!({ "timeout_seconds": 0 }),
        json!({ "wait_for": "delivery" }),
        json!({ "wait_for": "result" }),
    ] {
        let mut send = json!({ "to": recipient.address, "text": "refuse this send" });
        send.as_object_mut()
            .unwrap()
            .extend(arguments.as_object().unwrap().clone());
        let refused = sender_mcp.call("send_message", send);
        assert_eq!(refused["status"], "failure", "{refused}");
        assert_eq!(refused["reason"], "invalid_argument", "{refused}");
        assert!(refused["data"].get("id").is_none(), "{refused}");
        assert!(refused["data"].get("next").is_none(), "{refused}");
    }
    let db = rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM send_routes", [], |row| row
            .get::<_, u32>(0))
            .unwrap(),
        0
    );
    assert!(home.submitted_messages().is_empty());
    let removed = recipient_mcp.call("read_messages", json!({ "wait": true }));
    assert_eq!(removed["status"], "failure", "{removed}");
    assert_eq!(removed["reason"], "invalid_argument", "{removed}");
    assert!(removed["data"].get("next").is_none(), "{removed}");

    for timeout in [json!({}), json!({ "timeout_seconds": 0 })] {
        let empty = recipient_mcp.call("read_messages", timeout);
        assert_eq!(empty["status"], "success", "{empty}");
        assert_eq!(empty["data"]["messages"], json!([]), "{empty}");
        assert!(empty["data"].get("next").is_none(), "{empty}");
    }
    let refused = recipient_mcp.call("read_messages", json!({ "timeout_seconds": 1 }));
    assert_eq!(refused["status"], "failure", "{refused}");
    assert_eq!(refused["reason"], "unsupported", "{refused}");
    assert!(refused["data"].get("next").is_none(), "{refused}");

    let expected = ["first", "second", "third"].map(|text| {
        let receipt = sender_mcp.call(
            "send_message",
            json!({ "to": recipient.address, "text": text }),
        );
        assert_eq!(receipt["status"], "success", "{receipt}");
        assert_eq!(receipt["data"]["delivery"], "waiting_in_inbox", "{receipt}");
        assert!(receipt["data"].get("next").is_none(), "{receipt}");
        let id = receipt["data"]["id"].as_str().unwrap();
        let (inbox_number, _) = id.split_once('@').expect("full send ID");
        (inbox_number.to_owned(), text)
    });
    let read = recipient_mcp.call("read_messages", json!({ "timeout_seconds": 0 }));
    assert_eq!(read["status"], "success", "{read}");
    assert!(read["data"].get("next").is_none(), "{read}");
    let messages = read["data"]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), expected.len(), "{read}");
    for (message, (id, text)) in messages.iter().zip(expected) {
        assert_eq!(message["id"], id, "{message}");
        assert_eq!(message["text"], text, "{message}");
        assert_eq!(message["from"], sender.address, "{message}");
    }
    let history = recipient_mcp.call("read_messages", json!({ "last": 10 }));
    assert_eq!(history["data"]["messages"], json!(messages), "{history}");
}

#[test]
fn a_matching_read_finds_a_reply_already_typed_into_a_managed_terminal() {
    let home = TestHome::new("mcptypedreply");
    let ada = home.start_named_fake("ada", &[]);
    let bob = home.start_named_fake("bob", &[]);
    let mut ada_mcp = McpTestClient::open_configured(&home, &ada.id);
    let mut bob_mcp = McpTestClient::open_configured(&home, &bob.id);
    let request = "Please answer in a linked reply";
    let sent = ada_mcp.call(
        "send_message",
        json!({ "to": format!("#{}", bob.address), "text": request }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    assert_eq!(sent["data"]["delivery"], "waiting_in_inbox", "{sent}");
    let pasted_request = format!("{request} ");
    assert!(
        wait_until(secs(10), || home
            .submitted_messages()
            .iter()
            .filter(|message| message.lines().skip(1).eq([pasted_request.as_str()]))
            .count()
            == 1),
        "the request did not reach the fake terminal once"
    );
    let original = sent["data"]["id"].as_str().expect("full send ID");
    let (inbox_id, _) = original.split_once('@').unwrap();
    let text = "The linked reply is ready";
    let replied = bob_mcp.call(
        "send_message",
        json!({
            "to": ada.address, "text": text, "reply_to": format!("#{original}"),
        }),
    );
    assert_eq!(replied["status"], "success", "{replied}");
    assert_eq!(replied["data"]["delivery"], "waiting_in_inbox", "{replied}");
    let pasted = format!("{text} ");
    assert!(
        wait_until(secs(10), || home
            .submitted_messages()
            .iter()
            .any(|message| message.lines().skip(1).eq([pasted.as_str()]))),
        "the reply did not reach the fake terminal: {}",
        home.screen(&ada.address)
    );
    home.wait_for_terminal_delivery(2);
    let empty = ada_mcp.call("read_messages", json!({}));
    assert_eq!(empty["status"], "success", "{empty}");
    assert_eq!(empty["data"]["messages"], json!([]), "{empty}");
    let read = ada_mcp.call("read_messages", json!({ "reply_to": original }));
    assert_eq!(read["status"], "success", "{read}");
    assert!(read["data"].get("next").is_none(), "{read}");
    let messages = read["data"]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1, "{read}");
    let reply_id = replied["data"]["id"]
        .as_str()
        .unwrap()
        .split_once('@')
        .unwrap()
        .0;
    assert_eq!(messages[0]["id"], reply_id, "{read}");
    assert_eq!(messages[0]["from"], bob.address, "{read}");
    assert_eq!(messages[0]["text"], text, "{read}");
    assert_eq!(messages[0]["reply_to"], inbox_id, "{read}");
    for alias in [
        inbox_id.to_string(),
        format!("#{inbox_id}"),
        format!("#{original}"),
    ] {
        let same = ada_mcp.call("read_messages", json!({ "reply_to": alias }));
        assert_eq!(same["data"]["messages"], read["data"]["messages"], "{same}");
    }
}

fn available_cli_names(list: &Value) -> Value {
    assert!(list.get("settings_problem").is_none(), "{list}");
    json!(
        list["clis"]
            .as_array()
            .expect("cli.list rows")
            .iter()
            .filter(|row| row["available"] == true)
            .map(|row| row["cli"].as_str().expect("a CLI name"))
            .collect::<Vec<_>>()
    )
}

fn mcp_machine<'a>(roster: &'a Value, machine_id: &str) -> &'a Value {
    assert_eq!(roster["status"], "success", "{roster}");
    roster["data"]["machines"]
        .as_array()
        .expect("MCP machine rows")
        .iter()
        .find(|row| row["machine_id"] == machine_id)
        .unwrap_or_else(|| panic!("missing machine {machine_id}: {roster}"))
}

#[test]
fn mcp_9_mcp_cli_names_match_the_managed_and_guest_default_start_contexts() {
    let home = TestHome::new("mcpclis");
    let fake = &test_binaries().fakecli;
    install_program(&home.project, "project-only", fake);
    let command = format!("./project-only{}", std::env::consts::EXE_SUFFIX);
    std::fs::write(
        home.path.join("facade.json"),
        json!({
            "yolo": true,
            "clis": {
                "project-only": { "type": "fake", "command": command },
                "missing": { "type": "fake", "program": "missing-mcp-path-program" },
            },
        })
        .to_string(),
    )
    .unwrap();
    let agent = home.start_named_fake("observer", &[]);
    let mut wire = connect(&home);
    let hello = home.hello_result().unwrap();
    let machine_id = hello["machine_id"].as_str().unwrap();
    let env = home
        .isolating_env()
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>();
    let managed_names = available_cli_names(
        &wire.call_ok("cli.list", json!({ "folder": home.project, "env": env })),
    );
    let guest_names = available_cli_names(&wire.call_ok("cli.list", json!({})));
    assert!(
        managed_names
            .as_array()
            .unwrap()
            .contains(&json!("project-only"))
    );
    assert!(
        !guest_names
            .as_array()
            .unwrap()
            .contains(&json!("project-only"))
    );

    // This guest request below uses the same isolated PATH and explicit project folder as this
    // existing inventory query; no second discovery is needed for its expected available list.
    #[cfg(unix)]
    let start_available = {
        let names = managed_names
            .as_array()
            .unwrap()
            .iter()
            .map(|name| name.as_str().unwrap())
            .collect::<Vec<_>>();
        if names.is_empty() {
            "none".to_string()
        } else {
            names.join(", ")
        }
    };

    let mut managed = McpTestClient::open_configured(&home, &agent.id);
    let mut guest = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
    for (mcp, expected) in [(&mut managed, managed_names), (&mut guest, guest_names)] {
        let roster = mcp.call("list_agents", json!({}));
        let row = mcp_machine(&roster, machine_id);
        assert_eq!(row["status"], "answered", "{roster}");
        assert_eq!(row["clis"], expected, "{roster}");
        assert!(row.get("cli_error").is_none(), "{roster}");
    }

    #[cfg(unix)]
    {
        let refused = guest.call(
            "start_agent",
            json!({ "cli": "missing", "folder": home.project }),
        );
        assert_eq!(refused["status"], "failure", "{refused}");
        assert_eq!(refused["reason"], "not_found", "{refused}");
        // A same-machine guest retains the relay's nonempty environment. Its missing program is
        // on the terminal PATH, so neither the message nor its detail gets login-shell advice.
        assert_eq!(
            refused["data"]["program_not_on_path"],
            json!({ "program": "missing-mcp-path-program" })
        );
        let message = refused["message"].as_str().unwrap();
        let file = home.path.join("facade.json");
        let source = std::fs::read_to_string(&file).unwrap();
        let column = source.find("\"missing-mcp-path-program\"").unwrap() + 1;
        assert_eq!(
            message,
            format!(
                "{}:1:{column}: clis.missing.program is set to \"missing-mcp-path-program\", which \
                 was not found on the terminal's PATH in {}\nAvailable CLIs: {start_available}.",
                file.display(),
                home.project.display(),
            )
        );
    }
}

/// MCP-9 checks installed programs on each lookup, including with saved login defaults.
#[test]
fn mcp_9_mcp_discovery_checks_executables_on_each_listing() {
    let home = TestHome::new("mcp-cli-install");
    let directory = home.project.join("bin");
    let program = format!("installed-cli{}", std::env::consts::EXE_SUFFIX);
    std::fs::write(
        home.path.join("facade.json"),
        json!({
            "clis": {
                "installed-cli": {
                    "type": "custom",
                    "program": program,
                    "env": { "PATH": directory }
                }
            }
        })
        .to_string(),
    )
    .unwrap();
    let mut guest = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
    let machine = home.hello_result().unwrap();
    let machine_id = machine["machine_id"].as_str().unwrap();
    let mut listed = || {
        let roster = guest.call("list_agents", json!({}));
        let row = mcp_machine(&roster, machine_id);
        row["clis"]
            .as_array()
            .expect("CLI names")
            .contains(&json!("installed-cli"))
    };

    assert!(!listed());
    install_program(&directory, "installed-cli", &test_binaries().fakecli);
    assert!(listed());
    std::fs::remove_file(directory.join(program)).unwrap();
    assert!(!listed());
}

#[test]
fn an_opencode_start_refuses_model_and_effort_together() {
    let home = TestHome::new("mcp-opencode-options");
    std::fs::write(
        home.path.join("facade.json"),
        json!({ "clis": { "opencode": { "program": test_binaries().fakecli } } }).to_string(),
    )
    .unwrap();
    let caller = home.start_named_fake("caller", &[]);
    let mut tools = McpTestClient::open_configured(&home, &caller.id);
    let refused = tools.call(
        "start_agent",
        json!({
            "name": "worker", "cli": "opencode", "model": "example", "effort": "low",
        }),
    );
    assert_eq!(refused["status"], "failure", "{refused}");
    assert_eq!(refused["reason"], "unsupported", "{refused}");
    assert_eq!(
        refused["message"],
        "Facade Framework cannot set model or effort for OpenCode. Omit `model` and `effort` to use \
         the CLI's defaults."
    );
    assert!(home.listed_agent("worker").is_none());
}

#[test]
fn mcp_9_mcp_remote_cli_lookup_preserves_the_roster_when_settings_fail() {
    let local = TestHome::new("mcpclis-local");
    let remote = TestHome::new("mcpclis-remote");
    let programs = test_binaries();
    install_machine_ssh(
        &[("mcp-local", &local), ("mcp-peer", &remote)],
        &programs.facade,
    );
    std::fs::write(local.path.join("facade.json"), r#"{"yolo":true}"#).unwrap();
    let settings = remote.path.join("facade.json");
    std::fs::write(
        &settings,
        json!({
            "yolo": true,
            "clis": {
                "peer-only": { "type": "fake", "command": programs.fakecli },
                "peer-missing": { "type": "fake", "command": remote.folder().join("no-program") },
            },
        })
        .to_string(),
    )
    .unwrap();
    let mut local_wire = connect(&local);
    let _remote_wire = connect(&remote);
    let local_hello = local.hello_result().unwrap();
    let remote_hello = remote.hello_result().unwrap();
    let local_id = local_hello["machine_id"].as_str().unwrap();
    let remote_id = remote_hello["machine_id"].as_str().unwrap();
    for (home, id, name) in [
        (&local, local_id, "mcp-local"),
        (&remote, remote_id, "mcp-peer"),
    ] {
        home.run_facade_ok(&["machine", "rename", &id.replace('-', ""), name]);
    }
    local.run_facade_ok(&[
        "machine",
        "add",
        "--home",
        remote.path.to_str().unwrap(),
        "mcp-peer",
    ]);
    let witness = remote.start_named_fake("peer-witness", &[]);
    let observer = local.start_named_fake("observer", &[]);
    let mut mcp = McpTestClient::open_configured(&local, &observer.id);
    let scope = json!({ "scope": { "kind": "machine", "machine": "mcp-peer" } });
    let expected = available_cli_names(&local_wire.call_ok("cli.list", scope.clone()));
    assert!(expected.as_array().unwrap().contains(&json!("peer-only")));
    assert!(
        !expected
            .as_array()
            .unwrap()
            .contains(&json!("peer-missing"))
    );
    let roster = mcp.call("list_agents", json!({}));
    let peer = mcp_machine(&roster, remote_id);
    assert_eq!(peer["selector"], "mcp-peer", "{roster}");
    assert_eq!(peer["status"], "answered", "{roster}");
    assert_eq!(peer["clis"], expected, "{roster}");
    assert!(peer.get("cli_error").is_none(), "{roster}");

    std::fs::write(settings, "{").unwrap();
    let failed = local_wire.call_ok("cli.list", scope);
    let error = failed["settings_problem"]
        .as_str()
        .expect("a CLI settings error");
    let roster = mcp.call("list_agents", json!({}));
    let peer = mcp_machine(&roster, remote_id);
    assert_eq!(peer["status"], "answered", "{roster}");
    assert!(peer.get("clis").is_none(), "{roster}");
    assert_eq!(peer["cli_error"], error, "{roster}");
    assert!(
        mcp_machine(&roster, local_id)["clis"].is_array(),
        "{roster}"
    );
    assert!(
        roster["data"]["agents"]
            .as_array()
            .unwrap()
            .iter()
            .any(|agent| agent["id"] == witness.address),
        "{roster}"
    );
}

/// Both accepted argument shorthands use the public limit and reject invalid batches before typing.
#[test]
fn mcp_14_term_16_press_keys_checks_normalized_batches_before_typing() {
    let home = TestHome::new("mcpkeys");
    let pressed = home.project.join("pressed");
    let agent = home.start_named_fake("ada", &[("FAKECLI_KEYS", pressed.to_str().unwrap())]);
    assert!(wait_for_screen_text(&home, &agent.id, "❯"));
    let mut client = McpTestClient::open_configured(&home, &agent.id);

    let mut keys = vec!["界"];
    keys.extend(std::iter::repeat_n("A", 99));
    let arguments = json!({ "agent": agent.id, "keys": json!(keys).to_string() });
    let result = client.call("press_keys", arguments);
    assert_eq!(result["status"], "success", "{result}");

    let result = client.call("press_keys", json!({ "agent": agent.id, "keys": [] }));
    assert_eq!(result["reason"], "invalid_argument", "{result}");

    let too_many = json!(vec!["z"; 101]).to_string();
    let result = client.call("press_keys", json!({ "agent": agent.id, "keys": too_many }));
    assert_eq!(result["reason"], "invalid_argument", "{result}");
    assert!(
        result["message"].as_str().unwrap().contains("maximum: 100"),
        "{result}"
    );

    let result = client.call(
        "press_keys",
        json!({ "agent": agent.id, "keys": ["z", "eScApE"] }),
    );
    assert_eq!(result["reason"], "invalid_argument", "{result}");
    assert!(
        result["message"].as_str().unwrap().contains(r#"Use "Esc""#),
        "{result}"
    );

    let result = client.call("press_keys", json!({ "agent": agent.id, "keys": "eSc" }));
    assert_eq!(result["status"], "success", "{result}");
    let result = client.call(
        "press_keys",
        json!({ "agent": agent.id, "keys": ["ENTER"] }),
    );
    assert_eq!(result["status"], "success", "{result}");

    let mut expected = Vec::from("界".as_bytes());
    expected.extend_from_slice(&[b'A'; 99]);
    expected.extend_from_slice(b"\x1b\r");
    assert!(
        wait_until(secs(10), || std::fs::read(&pressed)
            .is_ok_and(|bytes| bytes == expected)),
        "{:?}",
        std::fs::read(&pressed)
    );
}

/// A managed agent can take whole long messages from its inbox while a draft holds terminal
/// delivery. Only the messages included in each inline page are delivered by the read.
#[test]
fn mcp_12_a_managed_read_delivers_only_whole_inline_messages() {
    let home = TestHome::new("mcp-managed-pages");
    let ada = home.start_named_fake("ada", &[]);
    let bob = home.start_named_fake("bob", &[]);
    type_draft(&home, "ada", "hold");
    let mut receiver = McpTestClient::open_configured(&home, &ada.id);
    let mut sender = McpTestClient::open_configured(&home, &bob.id);
    let long = ["x".repeat(5000), "y".repeat(5000)];
    let sends = long
        .each_ref()
        .map(|text| sender.call("send_message", json!({ "to": "ada", "text": text })));
    let store = rusqlite::Connection::open_with_flags(
        home.path.join("framework/facade.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    store.busy_timeout(secs(5)).unwrap();
    let pending = || {
        store
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE status = 'pending' AND text IN (?1, ?2)",
                [&long[0], &long[1]],
                |row| row.get::<_, u32>(0),
            )
            .unwrap()
    };
    assert!(
        wait_until(secs(10), || pending() == 2),
        "both sends are waiting behind the managed agent's draft"
    );

    let first = receiver.call("read_messages", json!({}));
    let first_page = first["data"]["messages"].as_array().expect("inline page");
    assert_eq!(first["status"], "success", "{first}");
    assert_eq!(first_page.len(), 1, "{first}");
    assert!(first["data"].get("file").is_none(), "{first}");
    assert!(first["data"].get("next").is_none(), "{first}");
    assert_eq!(pending(), 1, "only the returned message was delivered");
    let cursor = first["data"]["next_cursor"]
        .as_str()
        .expect("the second pending message needs another page");
    let second = receiver.call("read_messages", json!({ "after": cursor }));
    assert!(second["data"].get("next").is_none(), "{second}");
    let second_page = second["data"]["messages"].as_array().expect("inline page");
    assert_eq!(second["status"], "success", "{second}");
    assert_eq!(second_page.len(), 1, "{second}");
    assert!(second["data"].get("file").is_none(), "{second}");
    assert!(second["data"].get("next_cursor").is_none(), "{second}");

    let messages = [&first_page[0], &second_page[0]];
    let mut texts = messages.map(|message| message["text"].as_str().unwrap());
    texts.sort_unstable();
    assert_eq!(texts, [long[0].as_str(), long[1].as_str()]);
    let roster = home.agent_list();
    let bob_address = &roster["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "bob")
        .expect("Bob is still running")["address"];
    for message in messages {
        assert_eq!(&message["from"], bob_address, "{message}");
        let id = message["id"].as_str().expect("the inbox message number");
        assert!(id.strip_prefix('m').is_some_and(|number| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        }));
    }
    for receipt in sends {
        assert_eq!(receipt["status"], "success", "{receipt}");
        assert_eq!(receipt["data"]["delivery"], "waiting_in_inbox", "{receipt}");
        let address = receipt["data"]["id"].as_str().expect("the send receipt");
        let (number, _) = address.split_once('@').expect("a complete receipt address");
        assert!(messages.iter().any(|message| message["id"] == number));
    }
    let unread = receiver.call("read_messages", json!({}));
    assert_eq!(unread["data"]["messages"], json!([]), "{unread}");
    assert!(home.submitted_messages().is_empty());
}

/// facade-mcp serves a managed run or joins as a Guest at the first tool call. At the end of its
/// input it answers the calls still under way, then exits.
#[test]
fn mcp_2_facade_mcp_serves_its_agent_until_its_input_ends() {
    let home = TestHome::new("mcpends");
    home.start_facade_with(&[]);
    // An external relay receives connection instructions before it joins.
    let mut unconfigured = home
        .command(&test_binaries().mcp)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = [
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18" },
        }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "list_agents", "arguments": {} },
        }),
    ];
    // As a client does, it waits for the answer to initialize before its other requests.
    let mut input = unconfigured.stdin.take().unwrap();
    let mut output = std::io::BufReader::new(unconfigured.stdout.take().unwrap());
    let mut written = String::new();
    input
        .write_all(format!("{}\n", lines[0]).as_bytes())
        .unwrap();
    std::io::BufRead::read_line(&mut output, &mut written).unwrap();
    for line in &lines[1..] {
        input.write_all(format!("{line}\n").as_bytes()).unwrap();
    }
    drop(input);
    std::io::Read::read_to_string(&mut output, &mut written).unwrap();
    assert!(unconfigured.wait().unwrap().success());
    let answers: Vec<Value> = written
        .lines()
        .map(|line| facade_scenarios::serde_json::from_str(line).unwrap())
        .collect();
    let answered = |id: u64| {
        answers
            .iter()
            .find(|answer| answer["id"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(
        answered(1)["result"]["instructions"],
        facade_base::texts::instructions::for_connection()
    );
    assert_eq!(
        answered(2)["result"]["tools"].as_array().map(Vec::len),
        Some(8)
    );
    assert_eq!(
        answered(3)["result"]["structuredContent"]["status"],
        "success"
    );

    let ada = home.start_named_fake("ada", &[]);
    let mut ada = McpTestClient::open(&home, &ada.id);
    let ping = ada.send("ping", json!({}));
    let listed = ada.send(
        "tools/call",
        json!({ "name": "list_agents", "arguments": {} }),
    );
    let (answers, status) = ada.close(secs(20));
    assert!(status.success(), "{status:?}");
    let answered = |id: u64| {
        answers
            .iter()
            .find(|answer| answer["id"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(answered(ping)["result"], json!({}));
    assert_eq!(
        answered(listed)["result"]["structuredContent"]["data"]["agents"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
}

/// Requested screen lines are complete and inline in both Shell and MCP, above the former file
/// threshold. Read Screen can still read the saved screen after the agent has stopped.
#[test]
fn mcp_13_term_10_12_a_long_screen_is_complete_and_inline() {
    let empty = TestHome::new("mcp-screen-empty");
    for count in ["0", "2001", "-1"] {
        let refused = empty.run_facade(&["screen", "a1", "--lines", count]);
        assert_eq!(refused.status.code(), Some(2), "{}", stderr(&refused));
        assert!(stdout(&refused).is_empty());
        assert!(stderr(&refused).contains("expected a whole number from 1 to 2,000"));
        assert!(!socket_exists(&empty.daemon_socket()) && empty.processes().is_empty());
    }
    let home = TestHome::new("mcp-screen-inline");
    let screen_file = home.folder().join("initial-screen.txt");
    let expected = (1..=120)
        .map(|line| format!("line {line:03} [{}]", "x".repeat(62)))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(expected.chars().count() > 8_000);
    std::fs::write(&screen_file, &expected).unwrap();
    let target = home.start_named_fake(
        "long",
        &[("FAKECLI_SCREEN_FILE", screen_file.to_str().unwrap())],
    );
    let observer = home.start_named_fake("observer", &[]);
    let unrelated = home.start_named_fake("unrelated", &[]);
    let mut reader = McpTestClient::open_configured(&home, &observer.id);
    let read = reader.call(
        "read_screen",
        json!({ "agent": target.address, "lines": 200 }),
    );
    assert_eq!(read["status"], "success", "{read}");
    let data = &read["data"];
    assert_eq!(data["address"], target.address, "{read}");
    assert_eq!(data["agent_id"], target.id, "{read}");
    assert!(data.get("file").is_none() && data.get("next_cursor").is_none());
    let text = data["text"].as_str().expect("inline screen text");
    assert!(
        facade_base::model::terminal::plain(text).contains(&expected),
        "the screen must include all 120 output lines in order"
    );

    let shorter = reader.call("read_screen", json!({ "agent": "long", "lines": 4 }));
    assert_eq!(shorter["status"], "success", "{shorter}");
    let tail = shorter["data"]["text"]
        .as_str()
        .expect("inline screen minimum");
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(tail, lines[lines.len() - 4..].join("\n"));
    assert_eq!(shorter["data"]["line_count"], 4, "{shorter}");
    assert!(shorter["data"].get("next_cursor").is_none());
    let reference = home.inspect_agent(&target.address)["agent"]["reference"].clone();
    let wire = connect(&home).call_ok("agent.screen", json!({ "target": reference, "lines": 4 }));
    assert_eq!(wire["reference"], reference, "{wire}");
    assert_eq!(wire["line_count"], 4, "{wire}");
    assert_eq!(wire["text"], tail, "{wire}");
    assert_eq!(
        home.run_facade_ok(&["screen", &target.address, "--lines", "4"]),
        format!("{}\n", facade_base::model::terminal::plain(tail)),
        "the screen ends with a line break, so the shell's prompt starts on a line of its own"
    );

    let mut guest = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
    assert_eq!(guest.call("list_agents", json!({}))["status"], "success");
    let roster = home.agent_list();
    let guests: Vec<&Value> = roster["agents"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|agent| agent["type"] == "guest")
        .collect();
    assert_eq!(guests.len(), 1, "{guests:?}");
    let guest_address = guests[0]["address"].as_str().unwrap();
    let no_terminal = reader.call("read_screen", json!({ "agent": guest_address }));
    assert_eq!(no_terminal["status"], "failure", "{no_terminal}");
    assert_eq!(no_terminal["reason"], "unsupported", "{no_terminal}");
    assert!(
        no_terminal["message"]
            .as_str()
            .unwrap()
            .contains("guest with no terminal"),
        "{no_terminal}"
    );

    let stopped = reader.call("stop_agent", json!({ "agent": target.address }));
    assert_eq!(stopped["status"], "success", "{stopped}");
    assert_eq!(
        stopped["data"],
        json!({ "id": target.address, "outcome": "accepted" })
    );
    assert!(wait_until(LOADED_TIMEOUT, || !alive(&target.process)));
    for other in [&observer, &unrelated] {
        let live = home.inspect_agent(&other.address);
        assert_eq!(live["agent"]["pid"], other.pid, "{live}");
        assert_eq!(live["agent"]["process"], "running", "{live}");
        assert_eq!(process_identity(other.pid), other.process);
    }
    let after = reader.call(
        "read_screen",
        json!({ "agent": target.address, "lines": 200 }),
    );
    assert_eq!(after["status"], "success", "{after}");
    assert!(
        facade_base::model::terminal::plain(after["data"]["text"].as_str().unwrap())
            .contains(&expected),
        "the stopped agent retains the output"
    );
    let screen = connect(&home).call_ok("agent.screen", json!({ "target": "long", "lines": 200 }));
    assert_eq!(screen["text"], after["data"]["text"]);
    let shell = home.run_facade_ok(&["screen", "long", "--lines", "200"]);
    assert_eq!(
        shell,
        format!(
            "{}\n",
            facade_base::model::terminal::plain(screen["text"].as_str().unwrap())
        )
    );

    let address = after["data"]["address"].as_str().expect("an agent address");
    for (tool, args) in [
        ("stop_agent", json!({ "agent": address })),
        (
            "type_text",
            json!({ "agent": address, "text": "late input" }),
        ),
        ("press_keys", json!({ "agent": address, "keys": ["Enter"] })),
    ] {
        let denied = reader.call(tool, args);
        assert_eq!(denied["status"], "failure", "{tool}: {denied}");
        assert_eq!(denied["reason"], "ended", "{tool}: {denied}");
        assert!(denied["message"].as_str().unwrap().contains(address));
    }
}

/// MCP-9, MCP-10, MCP-13: Acceptance precedes the keeper stop, hides the run and keeps exact screen reads.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the debug keeper gate")]
fn mcp_10_a_stop_reports_acceptance_before_the_run_exits() {
    let home = TestHome::new("mcpstopwait");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-keeper-stop")]);
    let ada = home.start_named_fake("ada", &[]);
    let helper = home.start_named_fake("helper", &[]);
    let mut ada = McpTestClient::open_configured(&home, &ada.id);
    let stopped = ada.call("stop_agent", json!({ "agent": "helper" }));
    assert_eq!(
        stopped,
        json!({"status":"success","data":{"id":helper.address,"outcome":"accepted"}})
    );
    home.wait_for_gate("before-keeper-stop");
    assert!(alive(&helper.process));
    let listed = ada.call("list_agents", json!({}));
    assert!(
        listed["data"]["agents"]
            .as_array()
            .unwrap()
            .iter()
            .all(|agent| agent["id"] != helper.address)
    );
    let screen = ada.call("read_screen", json!({"agent":helper.address}));
    assert_eq!(screen["data"]["process"], "running", "{screen}");
    let keys = ada.call(
        "press_keys",
        json!({"agent":helper.address,"keys":["Enter"]}),
    );
    assert_eq!(keys["reason"], "ended", "{keys}");
    home.release_gate("before-keeper-stop");
    let ended = || {
        home.agent_from_watch("helper")
            .is_some_and(|agent| agent["process"] == "ended")
    };
    assert!(wait_until(secs(10), ended), "the stop went on");
    let after = ada.call("read_screen", json!({ "agent": helper.address }));
    assert_eq!(after["status"], "success", "{after}");
    assert_eq!(after["data"]["process"], "ended", "{after}");
}

/// A daemon that starts deletes the result files no one can use any more: a file of messages once
/// the first message in it is no longer kept, or whose name gives no message, and files of screens
/// and of lists of agents older than thirty days. Other files stay.
#[test]
fn life_46_store_13_a_starting_daemon_deletes_result_files_no_one_can_use() {
    let home = TestHome::new("mcpcleanup");
    connect(&home);
    home.wait_for_idle_exit();
    let connection = rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    connection
        .execute(
            "INSERT INTO messages (number, \"from\", \"to\", text, at, status, text_written) \
             VALUES (1, 'human', 'a1', 'hi', ?1, 'failure', 'none')",
            [facade_base::time::iso_now()],
        )
        .unwrap();
    drop(connection);
    let results = home.path.join("framework/results");
    facade_base::files::create_private_folder_all(&results).unwrap();
    let month = std::time::Duration::from_secs(31 * 24 * 60 * 60);
    for (name, age) in [
        (
            "messages-20261111T000000000Z-1-0.txt",
            std::time::Duration::ZERO,
        ),
        ("messages-m1-20261111T000000000Z-1-1.txt", month),
        (
            "messages-m9-20261111T000000000Z-1-2.txt",
            std::time::Duration::ZERO,
        ),
        ("agents-20261010T000000000Z-1-0.json", month),
        (
            "agents-20261111T000000000Z-1-1.json",
            std::time::Duration::ZERO,
        ),
        ("screen-20261010T000000000Z-1-0.json", month),
        (
            "screen-20261111T000000000Z-1-1.json",
            std::time::Duration::ZERO,
        ),
        ("notes.txt", month),
    ] {
        std::fs::write(results.join(name), "x").unwrap();
        std::fs::File::options()
            .write(true)
            .open(results.join(name))
            .unwrap()
            .set_modified(std::time::SystemTime::now() - age)
            .unwrap();
    }
    connect(&home);
    let mut left: Vec<String> = std::fs::read_dir(&results)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort_unstable();
    assert_eq!(
        left,
        [
            "agents-20261111T000000000Z-1-1.json",
            "messages-m1-20261111T000000000Z-1-1.txt",
            "notes.txt",
            "screen-20261111T000000000Z-1-1.json"
        ],
        "a file of messages goes with its first message, whatever its age"
    );
}

/// The calls whose responses a golden file records, each with its response. What differs from one
/// run to the next is written as a placeholder: the test's folders, machine IDs, build version,
/// and timestamps.
struct Golden {
    cases: serde_json::Map<String, Value>,
    /// Texts that differ from run to run, longest first, each with what stands for it.
    placeholders: Vec<(String, &'static str)>,
    /// Whole values that differ from run to run, such as the name Facade Framework picks for a
    /// guest from its pool, each with what stands for it.
    values: Vec<(String, &'static str)>,
}

impl Golden {
    /// Responses given in `home`, whose runs work in its project and whose guests in its Facade home,
    /// where their servers start.
    fn new(home: &TestHome) -> Golden {
        let canonical =
            |path: &std::path::Path| facade_base::files::real_path(path).unwrap_or(path.into());
        let mut placeholders = Vec::new();
        for folder in [home.folder().to_path_buf(), canonical(home.folder())] {
            placeholders.push((folder.to_string_lossy().into_owned(), "<test>"));
        }
        placeholders.push((env!("CARGO_PKG_VERSION").to_string(), "<version>"));
        let hello = home.hello_result().expect("the golden test's daemon");
        let machine = hello["machine_id"].as_str().expect("the machine ID");
        let selector = machine.replace('-', "");
        home.run_facade_ok(&["machine", "rename", &selector, "golden-host"]);
        placeholders.push((machine.to_string(), "<machine ID>"));
        placeholders.push((selector, "<compact machine ID>"));
        placeholders.push((
            facade_base::address::short_machine_id(machine),
            "<short machine ID>",
        ));
        placeholders.sort_by_key(|(text, _)| std::cmp::Reverse(text.len()));
        Golden {
            cases: serde_json::Map::new(),
            placeholders,
            values: Vec::new(),
        }
    }

    /// Records that a value equal to `varies`, such as a guest's picked name, is written as
    /// `placeholder`.
    fn value_varies(&mut self, varies: &str, placeholder: &'static str) {
        self.values.push((varies.to_string(), placeholder));
    }

    /// Records `response` to `call` as case `case`.
    fn record(&mut self, case: &str, call: Value, response: &Value) {
        let recorded = self.with_placeholders(&json!({ "call": call, "response": response }));
        assert!(
            self.cases.insert(case.to_string(), recorded).is_none(),
            "case {case:?} is recorded twice"
        );
    }

    /// Calls `tool` with `arguments` and records its result envelope as case `case`.
    fn call(
        &mut self,
        client: &mut McpTestClient,
        case: &str,
        tool: &str,
        arguments: Value,
    ) -> Value {
        self.call_in(client, case, tool, arguments, Value::Null)
    }

    /// Calls `tool` with `arguments`, and with `meta` as its `_meta` unless it is null, as a CLI
    /// names a call's session there, and records its result envelope as case `case`.
    fn call_in(
        &mut self,
        client: &mut McpTestClient,
        case: &str,
        tool: &str,
        arguments: Value,
        meta: Value,
    ) -> Value {
        let envelope = client.call_in(tool, arguments.clone(), meta.clone());
        let mut call = json!({ "tool": tool, "arguments": arguments });
        if !meta.is_null() {
            call["_meta"] = meta;
        }
        self.record(case, call, &envelope);
        envelope
    }

    /// `value` with each placeholder in place of what it stands for, and each time in Facade Framework's form
    /// as `<time>`, also inside a text such as the model's copy of a result. A time in any other
    /// form stays as it is, so that a change to the form shows.
    fn with_placeholders(&self, value: &Value) -> Value {
        match value {
            Value::Object(members) => Value::Object(
                members
                    .iter()
                    .map(|(name, member)| (name.clone(), self.with_placeholders(member)))
                    .collect(),
            ),
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|item| self.with_placeholders(item))
                    .collect(),
            ),
            Value::String(text) if is_facade_time(text) => json!("<time>"),
            Value::String(text) => match self.values.iter().find(|(varies, _)| varies == text) {
                Some((_, placeholder)) => json!(placeholder),
                None => Value::String(slashed_after_placeholders(&with_facade_times(
                    &self
                        .placeholders
                        .iter()
                        .fold(text.clone(), |text, (varies, placeholder)| {
                            text.replace(varies.as_str(), placeholder)
                        }),
                ))),
            },
            other => other.clone(),
        }
    }

    /// Checks the recorded responses against `framework/tests/golden/<name>`, after writing them there
    /// where `FACADE_REGENERATE` is set. The file holds each response's values with their keys in
    /// order.
    fn check(self, name: &str) {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("golden")
            .join(name);
        let cases = Value::Object(self.cases);
        let now = format!("{}\n", serde_json::to_string_pretty(&cases).unwrap());
        if std::env::var_os("FACADE_REGENERATE").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &now).unwrap();
        }
        // A checkout may turn the file's line endings into CRLF, as Git does on Windows.
        let recorded = std::fs::read_to_string(&path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        if recorded == now {
            return;
        }
        let recorded: Value = serde_json::from_str(&recorded).unwrap_or_default();
        let differs = cases.as_object().unwrap().iter().find(|(case, response)| {
            recorded.get(case.as_str()).map(Value::to_string) != Some(response.to_string())
        });
        let how = match differs {
            Some((case, now)) => {
                format!(
                    "case {case:?}\nrecorded: {}\nnow:      {now}",
                    recorded[case]
                )
            }
            None => "its cases differ in number or order".to_string(),
        };
        panic!(
            "framework/tests/golden/{name} differs: {how}\nWhere the change is meant, regenerate it: \
             FACADE_REGENERATE=1 cargo test -p facade-scenarios --test mcp golden_file_records"
        );
    }
}

/// The way a golden test reaches the MCP server: through the `facade-mcp` program, or straight to
/// the daemon's own server over a relay connection, as the relay reaches it. Both get the same
/// responses.
#[derive(Clone, Copy)]
enum Through {
    Program,
    Relay,
}

impl Through {
    /// The MCP server of `agent`.
    fn open(self, home: &TestHome, agent: &str) -> McpTestClient {
        match self {
            Through::Program => McpTestClient::open_configured(home, agent),
            Through::Relay => McpTestClient::relay_configured(home, agent),
        }
    }

    /// The server in `cli`'s own settings, `--guest <cli>`, with `env` in its environment.
    fn open_guest(self, home: &TestHome, cli: &str, env: &[(&str, &str)]) -> McpTestClient {
        match self {
            Through::Program => McpTestClient::open_guest(home, cli, env),
            Through::Relay => McpTestClient::relay(home, &["--guest", cli], env),
        }
    }
}

/// Waits until the tools of each agent `named` are there: its CLI's own server has answered its
/// `tools/list`, as the test CLI's does soon after it starts.
fn wait_for_tools(home: &TestHome, named: &[&str]) {
    for name in named {
        assert!(
            wait_until(secs(30), || home
                .agent_from_watch(name)
                .is_some_and(|row| row["tools_state"] == "available")),
            "{name}'s tools: {:?}",
            home.agent_from_watch(name)
        );
    }
}

/// `text` with each path that follows a placeholder, such as `<test>\project`, written with `/`, as
/// the golden files record it on every system. On Unix nothing changes.
fn slashed_after_placeholders(text: &str) -> String {
    if cfg!(unix) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut in_path = false;
    for c in text.chars() {
        match c {
            '>' => in_path = true,
            '\\' if in_path => {
                out.push('/');
                continue;
            }
            c if c.is_whitespace() || c == '"' || c == '\'' || c == ',' => in_path = false,
            _ => {}
        }
        out.push(c);
    }
    out
}

/// `text` with each time in Facade Framework's form inside it written as `<time>`.
fn with_facade_times(text: &str) -> String {
    const LENGTH: usize = "dddd-dd-ddTdd:dd:dd.dddZ".len();
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(next) = rest.chars().next() {
        if rest.is_char_boundary(LENGTH.min(rest.len()))
            && rest.len() >= LENGTH
            && is_facade_time(&rest[..LENGTH])
        {
            out.push_str("<time>");
            rest = &rest[LENGTH..];
        } else {
            out.push(next);
            rest = &rest[next.len_utf8()..];
        }
    }
    out
}

/// Whether `text` is a time as Facade Framework writes one: UTC, with milliseconds, such as
/// `2026-11-14T21:41:37.642Z`. The form is written out here rather than read from Facade Framework's own
/// code, so that a change to the form shows.
fn is_facade_time(text: &str) -> bool {
    const FORM: &str = "dddd-dd-ddTdd:dd:dd.dddZ";
    text.len() == FORM.len()
        && text
            .bytes()
            .zip(FORM.bytes())
            .all(|(byte, form)| match form {
                b'd' => byte.is_ascii_digit(),
                _ => byte == form,
            })
}

/// Each tool responds to its usual calls, and to the most common mistakes with it, as
/// `framework/tests/golden/mcp-responses.json` records: each response's values, with their keys in
/// order, and the model's text reading as the same value as the structured result. Moving the tools
/// changes none of them; a change meant to a response regenerates the file in the same commit.
#[test]
fn mcp_3_11_12_17_each_tool_responds_as_its_golden_file_records() {
    each_tool_responds_as_recorded(Through::Program);
}

/// The daemon's own MCP server, reached over a relay connection, responds as `facade-mcp` does.
#[test]
fn sec_28_each_tool_responds_through_a_relay_connection_as_its_golden_file_records() {
    each_tool_responds_as_recorded(Through::Relay);
}

fn each_tool_responds_as_recorded(through: Through) {
    let home = TestHome::new("mcpgolden");
    home.start_facade_with(&[]);
    let mut golden = Golden::new(&home);
    let ada = home.start_named_fake("ada", &[]);
    let bob = home.start_named_fake("bob", &[]);
    wait_for_tools(&home, &["ada", "bob"]);
    let cwd = home.agent_from_watch("ada").unwrap()["cwd"].clone();
    let mut ada = through.open(&home, &ada.id);
    let mut bob = through.open(&home, &bob.id);
    golden.record(
        "initialize",
        json!({ "method": "initialize" }),
        &ada.initialized(),
    );
    let listed = ada.request("tools/list", json!({}));
    golden.record("tools/list", json!({ "method": "tools/list" }), &listed);

    golden.call(&mut ada, "list_agents", "list_agents", json!({}));
    golden.call(
        &mut ada,
        "start_agent",
        "start_agent",
        json!({ "name": "helper", "cli": "fake", "folder": cwd }),
    );
    golden.call(
        &mut ada,
        "start_agent with the old path argument",
        "start_agent",
        json!({ "name": "other", "cli": "fake", "path": cwd }),
    );
    golden.call(
        &mut ada,
        "start_agent with the old worktree object",
        "start_agent",
        json!({ "name": "other", "cli": "fake", "worktree": { "branch": "review" } }),
    );
    golden.call(
        &mut ada,
        "start_agent with the old window argument",
        "start_agent",
        json!({ "name": "other", "cli": "fake", "window": "terminal" }),
    );
    let names = facade_drivers::test_support::names(|_| true).join(", ");
    golden.placeholders.push((names, "<configured CLIs>"));
    golden.call(
        &mut ada,
        "start_agent of a CLI that is not configured",
        "start_agent",
        json!({ "name": "other", "cli": "nope", "folder": cwd }),
    );
    golden.placeholders.pop();

    let sent = golden.call(
        &mut ada,
        "send_message",
        "send_message",
        json!({ "to": "a2@golden-host", "text": "hello bob" }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    assert_eq!(sent["data"]["id"], "m1@golden-host", "{sent}");
    assert_eq!(sent["data"]["delivery"], "waiting_in_inbox", "{sent}");
    assert!(sent["data"].get("next").is_none(), "{sent}");
    assert!(wait_until(secs(10), || home
        .submitted_messages()
        .iter()
        .any(|message| message.contains("hello bob"))));
    golden.call(
        &mut ada,
        "send_message without a recipient",
        "send_message",
        json!({ "text": "hello" }),
    );
    golden.call(
        &mut ada,
        "send_message to an agent that does not exist",
        "send_message",
        json!({ "to": "a99@golden-host", "text": "hello" }),
    );
    golden.call(
        &mut ada,
        "send_message to the retired human recipient",
        "send_message",
        json!({ "to": "#human", "text": "bob has the task" }),
    );
    golden.call(
        &mut ada,
        "read_messages with nothing new",
        "read_messages",
        json!({}),
    );
    // A draft holds Ada's terminal, so Ada takes Bob's reply from the inbox.
    type_draft(&home, "ada", "my draft");
    let waiting = json!({
        "name": "read_messages",
        "arguments": { "reply_to": sent["data"]["id"] },
    });
    let reply = json!({
        "name": "send_message",
        "arguments": {
            "to": "ada", "text": "hi ada", "reply_to": "m1",
        },
    });
    let replied = bob.request("tools/call", reply.clone());
    assert_eq!(
        replied["result"]["structuredContent"]["status"], "success",
        "{replied}"
    );
    let awaiting = ada.send("tools/call", waiting.clone());
    let read = ada
        .answer(awaiting, secs(40))
        .expect("Ada's read is answered");
    assert_eq!(
        read["result"]["structuredContent"]["data"]["messages"][0]["text"], "hi ada",
        "{read}"
    );
    golden.record(
        "read_messages of a linked reply",
        json!({ "method": "tools/call", "params": waiting }),
        &read,
    );
    assert_eq!(
        replied["result"]["structuredContent"]["data"]["delivery"], "waiting_in_inbox",
        "{replied}"
    );
    golden.record(
        "send_message replying to a local inbox number",
        json!({ "method": "tools/call", "params": reply }),
        &replied,
    );
    home.erase_typed("ada", "my draft");
    golden.call(
        &mut ada,
        "read_messages after a message",
        "read_messages",
        json!({ "after": "m2" }),
    );
    golden.call(
        &mut ada,
        "read_messages of the last message",
        "read_messages",
        json!({ "last": 1 }),
    );

    assert!(
        wait_for_screen_text(&home, "helper", "❯"),
        "{}",
        home.screen("helper")
    );
    golden.call(
        &mut ada,
        "type_text",
        "type_text",
        json!({ "agent": "a3@golden-host", "text": "hello there", "enter": true }),
    );
    golden.call(
        &mut ada,
        "type_text to an agent that does not exist",
        "type_text",
        json!({ "agent": "a99@golden-host", "text": "hello" }),
    );
    golden.call(
        &mut ada,
        "type_text with empty text and enter",
        "type_text",
        json!({ "agent": "helper", "text": "", "enter": true }),
    );
    golden.call(
        &mut ada,
        "type_text with a control character",
        "type_text",
        json!({ "agent": "helper", "text": "before\u{1b}after" }),
    );
    golden.call(
        &mut ada,
        "press_keys",
        "press_keys",
        json!({ "agent": "a3@golden-host", "keys": ["h", "i", "Enter"] }),
    );
    golden.call(
        &mut ada,
        "press_keys without keys",
        "press_keys",
        json!({
            "agent": "helper",
            "keys": ["Escape", "Return", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"],
        }),
    );
    golden.call(
        &mut ada,
        "press_keys of a key it does not know",
        "press_keys",
        json!({ "agent": "helper", "keys": ["Hyper+Q"] }),
    );
    // The test CLI logs a submitted line before it draws it: the screen is read once it shows the
    // last one.
    assert!(
        wait_for_screen_text(&home, "helper", "> hi"),
        "{}",
        home.screen("helper")
    );
    golden.call(
        &mut ada,
        "read_screen",
        "read_screen",
        json!({ "agent": "a3@golden-host" }),
    );
    golden.call(
        &mut ada,
        "press_keys of Esc",
        "press_keys",
        json!({ "agent": "helper", "keys": ["Esc"] }),
    );
    golden.call(
        &mut ada,
        "read_screen of lines that are not a number",
        "read_screen",
        json!({ "agent": "helper", "lines": "12" }),
    );
    golden.call(
        &mut ada,
        "read_screen with the old last argument",
        "read_screen",
        json!({ "agent": "helper", "last": 4 }),
    );
    golden.call(
        &mut ada,
        "read_screen with both last and lines",
        "read_screen",
        json!({ "agent": "helper", "last": 4, "lines": 4 }),
    );
    let retried = golden.call(
        &mut ada,
        "read_screen retried with lines",
        "read_screen",
        json!({ "agent": "helper", "lines": 4 }),
    );
    assert_eq!(retried["status"], "success", "{retried}");
    assert_eq!(retried["data"]["process"], "running");
    assert_eq!(retried["data"]["text"].as_str().unwrap().lines().count(), 4);
    golden.call(
        &mut ada,
        "read_screen of an agent that does not exist",
        "read_screen",
        json!({ "agent": "a99@golden-host" }),
    );
    golden.call(
        &mut ada,
        "stop_agent",
        "stop_agent",
        json!({ "agent": "a3@golden-host" }),
    );
    golden.call(
        &mut ada,
        "stop_agent of an agent that does not exist",
        "stop_agent",
        json!({ "agent": "a99@golden-host" }),
    );
    home.wait_for_agent_end("helper");
    for (tool, arguments) in [
        ("stop_agent", json!({ "agent": "a3@golden-host" })),
        (
            "type_text",
            json!({ "agent": "a3@golden-host", "text": "late" }),
        ),
        (
            "press_keys",
            json!({ "agent": "a3@golden-host", "keys": ["Enter"] }),
        ),
        (
            "read_screen",
            json!({ "agent": "a3@golden-host", "lines": 4 }),
        ),
    ] {
        golden.call(
            &mut ada,
            &format!("{tool} of a stopped agent"),
            tool,
            arguments,
        );
    }

    golden.call(
        &mut ada,
        "start_agent with a prompt",
        "start_agent",
        json!({
            "name": "twin", "cli": "fake", "folder": cwd,
            "prompt": "Read the README and summarize it.",
        }),
    );
    let defaulted = golden.call(
        &mut ada,
        "start_agent without a folder",
        "start_agent",
        json!({ "name": "defaulted", "cli": "fake" }),
    );
    assert_eq!(defaulted["status"], "success", "{defaulted}");
    assert_eq!(defaulted["data"]["folder"], cwd);
    let subfolder = home.project.join("inside");
    std::fs::create_dir(&subfolder).unwrap();
    let relative = golden.call(
        &mut ada,
        "start_agent in a relative folder",
        "start_agent",
        json!({ "name": "relative", "cli": "fake", "folder": "inside" }),
    );
    assert_eq!(relative["status"], "success", "{relative}");
    let subfolder = facade_base::files::real_path(&subfolder).unwrap();
    assert_eq!(relative["data"]["folder"], json!(subfolder));
    golden.check("mcp-responses.json");
}

/// Each built-in CLI's user entry can open a Guest connection with the same eight tools. The
/// fixture records discovery, the first tool call, and a complete conversation with a Guest.
#[test]
fn mcp_3_each_cli_s_guest_server_responds_as_its_golden_file_records() {
    each_cli_s_guest_server_responds_as_recorded(Through::Program);
}

/// The daemon's own MCP server, reached over a relay connection, serves each CLI's guests as
/// `facade-mcp --guest` does.
#[test]
fn each_cli_s_guest_server_responds_through_a_relay_connection_as_its_golden_file_records() {
    each_cli_s_guest_server_responds_as_recorded(Through::Relay);
}

fn each_cli_s_guest_server_responds_as_recorded(through: Through) {
    let mut recorded = Golden {
        cases: serde_json::Map::new(),
        placeholders: Vec::new(),
        values: Vec::new(),
    };
    // Guest discovery uses the machine's login environment. Enable only the fixture CLI.
    let clis: serde_json::Map<_, _> = facade_drivers::catalog()
        .clis()
        .iter()
        .filter(|cli| cli.name() != "fake")
        .map(|cli| (cli.name().to_owned(), json!({ "enabled": false })))
        .collect();
    let settings = json!({ "names": [], "clis": clis }).to_string();

    // In each call's `_meta`, under the CLI's key, or else in the server's environment.
    for (cli, variable, meta_key) in [
        ("claude", Some("CLAUDE_CODE_SESSION_ID"), None),
        ("codex", None, Some("sessionId")),
        ("agy", None, Some("antigravity.google/root_conversation_id")),
        ("muse", Some("MUSE_SESSION_ID"), None),
        ("opencode", None, Some("ai.opencode/sessionID")),
        ("pi", None, None),
    ] {
        // Each direct relay case uses a fresh machine so the test process's PID does not
        // reconnect a Guest from the preceding CLI's case.
        let home = TestHome::new(&format!("mcpgold-{cli}"));
        std::fs::write(home.path.join("facade.json"), &settings).unwrap();
        let host = home.start_named_fake("host", &[]);
        wait_for_tools(&home, &["host"]);
        // The host's server is its own relay program. A direct connection comes from this test's
        // process, which the daemon knows as the guest once the guest joins: each relay is a
        // process of its own.
        let mut host = Through::Program.open(&home, &host.id);
        let tools = host.request("tools/list", json!({}))["result"].clone();
        let mut golden = Golden::new(&home);

        let session = format!("{cli}-golden");
        let named = variable.map(|key| (key, session.as_str()));
        let mut server = through.open_guest(&home, cli, named.as_slice());
        let mut started = json!({ "method": "initialize", "server": ["--guest", cli] });
        if let Some((key, value)) = named {
            started["environment"] = json!({ key: value });
        }
        golden.record(
            &format!("initialize by {cli}'s guest server"),
            started,
            &server.initialized(),
        );
        assert_eq!(
            server.request("tools/list", json!({}))["result"],
            tools,
            "{cli}'s guests get a run's tools"
        );
        let meta = meta_key.map_or(Value::Null, |key| json!({ key: session }));
        assert_eq!(home.list_table().column("Reference"), ["a1@golden-host"]);
        let listed = server.call_in("list_agents", json!({}), meta.clone());
        assert_eq!(listed["status"], "success", "{listed}");
        let rows = listed["data"]["agents"]
            .as_array()
            .expect("the active roster");
        let guests: Vec<&Value> = rows.iter().filter(|row| row["type"] == "guest").collect();
        assert_eq!(
            guests.len(),
            1,
            "each user entry joins once when it calls a tool"
        );
        // Facade Framework names a guest from its pool of names.
        let name = guests[0]["name"].as_str().expect("the guest's name");
        golden.value_varies(name, "<guest name>");
        let mut call = json!({ "tool": "list_agents", "arguments": {} });
        if !meta.is_null() {
            call["_meta"] = meta.clone();
        }
        golden.record(&format!("list_agents by {cli}'s guest"), call, &listed);
        if cli == "codex" {
            record_guest_exchange(&mut golden, &mut host, &mut server, &meta);
        }
        recorded.cases.append(&mut golden.cases);
    }
    recorded.check("mcp-guest-responses.json");
}

fn record_guest_exchange(
    golden: &mut Golden,
    host: &mut McpTestClient,
    guest: &mut McpTestClient,
    meta: &Value,
) {
    let message = json!({
        "to": "a2@golden-host", "text": "hello guest",
    });
    let receipt = host.call("send_message", message.clone());
    assert_eq!(receipt["status"], "success", "{receipt}");
    let read = golden.call_in(
        guest,
        "read_messages waiting as a guest",
        "read_messages",
        json!({ "timeout_seconds": 30 }),
        meta.clone(),
    );
    assert_eq!(read["data"]["messages"][0]["text"], "hello guest", "{read}");
    assert_eq!(receipt["data"]["delivery"], "waiting_in_inbox", "{receipt}");
    golden.record(
        "send_message to a guest",
        json!({ "tool": "send_message", "arguments": message }),
        &receipt,
    );
    let reply = golden.call_in(
        guest,
        "send_message from a guest",
        "send_message",
        json!({
            "to": "a1@golden-host",
            "text": "hello host",
            "reply_to": read["data"]["messages"][0]["id"],
        }),
        meta.clone(),
    );
    assert_eq!(reply["status"], "success", "{reply}");
    assert_eq!(reply["data"]["delivery"], "waiting_in_inbox", "{reply}");
    assert!(reply["data"].get("next").is_none(), "{reply}");
}
