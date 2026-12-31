//! External relays join as Guests when they first call a tool. The scenarios exercise their
//! identity, reach, reply waits and delivery through Facade Framework.

use std::path::Path;
use std::process::Stdio;

use facade_scenarios::notices::says_not_delivered;
use facade_scenarios::resume::report_session;
use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

#[test]
fn the_installed_shell_and_relay_select_their_own_facade_home() {
    let mut installed = TestHome::new("installed-home");
    // An implicit relay resolves its installation before deriving the socket key (LIFE-44, DAPI-2).
    installed.path = facade_base::files::real_path(&installed.path).unwrap();
    let explicit = TestHome::new("explicit-home");
    let default = TestHome::new_default("default-home");
    let binaries = test_binaries();
    let facade = format!("facade{}", std::env::consts::EXE_SUFFIX);
    let relay = format!("facade-mcp{}", std::env::consts::EXE_SUFFIX);
    let installed_bin = installed.path.join("framework/bin");
    let default_bin = default.path.join("framework/bin");
    for home in [&installed, &explicit, &default] {
        std::fs::write(home.path.join("facade.json"), r#"{"yolo":true}"#).unwrap();
    }
    for home in [&installed, &default] {
        let output = home
            .command(&binaries.facade)
            .env_remove("FACADE_TEST_LINK_PROGRAMS")
            .args(["daemon", "--install-only"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
    }
    explicit.start_fake("explicit-home");
    default.start_fake("default-home");

    let command = |program: &Path, selected: Option<&Path>| {
        let mut command = default.command(program);
        command
            .env("HOME", default.folder())
            .env("USERPROFILE", default.folder())
            .env_remove("FACADE_HOME");
        if let Some(home) = selected {
            command.env("FACADE_HOME", home);
        }
        command
    };
    let mut external = McpTestClient::spawn(&installed, command(&installed_bin.join(&relay), None));
    assert!(
        installed.hello_result().is_some(),
        "the installed relay wakes its own daemon"
    );
    installed.start_fake("installed-home");
    let listed = |client: &mut McpTestClient| {
        let response = client.call("list_agents", json!({}));
        assert_eq!(response["status"], "success", "{response}");
        response["data"]["agents"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["type"] == "managed")
            .map(|row| row["name"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(listed(&mut external), ["installed-home"]);
    let mut overridden = McpTestClient::spawn(
        &explicit,
        command(&installed_bin.join(&relay), Some(&explicit.path)),
    );
    assert_eq!(listed(&mut overridden), ["explicit-home"]);
    let mut development = McpTestClient::spawn(&default, command(&binaries.mcp, None));
    assert_eq!(listed(&mut development), ["default-home"]);

    for (program, selected, expected) in [
        (installed_bin.join(&facade), None, "installed-home"),
        (
            installed_bin.join(&facade),
            Some(explicit.path.as_path()),
            "explicit-home",
        ),
        (std::path::PathBuf::from(&facade), None, "default-home"),
        (binaries.facade.clone(), None, "default-home"),
    ] {
        let output = command(&program, selected)
            .env(
                "PATH",
                format!(
                    "{}{PATH_SEPARATOR}{}",
                    default_bin.display(),
                    default.test_path()
                ),
            )
            .args(["list", "--local"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        let table = Table::parse(&stdout(&output));
        assert!(table.row("Name", expected).is_some(), "{}", stdout(&output));
    }

    let uppercase = installed.path.join("Framework/BIN");
    if uppercase.is_dir() {
        let mut client = McpTestClient::spawn(&installed, command(&uppercase.join(&relay), None));
        assert_eq!(listed(&mut client), ["installed-home"]);
        let output = command(&uppercase.join(&facade), None)
            .args(["list", "--local"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        assert!(
            Table::parse(&stdout(&output))
                .row("Name", "installed-home")
                .is_some(),
            "{}",
            stdout(&output)
        );
    }
    #[cfg(unix)]
    {
        let link = default.folder().join("linked-installation");
        std::os::unix::fs::symlink(&installed.path, &link).unwrap();
        let program = link.join("framework/bin").join(&relay);
        let mut client = McpTestClient::spawn(&installed, command(&program, None));
        assert_eq!(listed(&mut client), ["installed-home"]);
        let program =
            std::path::PathBuf::from(format!("{}/framework//bin/{relay}", default.path.display()));
        let mut client = McpTestClient::spawn(&default, command(&program, None));
        assert_eq!(listed(&mut client), ["default-home"]);
    }
}

#[cfg(unix)]
#[test]
fn an_installed_relay_reaches_an_existing_home_with_repeated_separators() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let mut home = TestHome::new("installed-home-spelling");
    let physical = home.path.clone();
    home.path = std::path::PathBuf::from(format!("{}//home", home.folder().display()));
    assert_ne!(home.path.as_os_str(), physical.as_os_str());
    let binaries = test_binaries();
    let output = home
        .command(&binaries.facade)
        .env_remove("FACADE_TEST_LINK_PROGRAMS")
        .args(["daemon", "--install-only"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    home.start_fake("spelled-home");
    let live = home
        .hello_result()
        .expect("the explicitly addressed daemon");

    let relay = physical.join("framework/bin/facade-mcp");
    let mut command = home.command(&relay);
    command.env_remove("FACADE_HOME");
    let mut client = McpTestClient::spawn(&home, command);
    let reply = client.call("list_agents", json!({}));
    assert_eq!(reply["status"], "success", "{reply}");
    assert!(
        reply["data"]["agents"]
            .as_array()
            .unwrap()
            .iter()
            .any(|agent| { agent["type"] == "managed" && agent["name"] == "spelled-home" })
    );
    assert_eq!(home.hello_result().unwrap()["pid"], live["pid"]);
    let resolved = facade_base::files::real_path(&physical).unwrap();
    assert!(
        !facade_base::paths::daemon_socket_for(&resolved)
            .unwrap()
            .exists()
    );

    // A previously published Shell exits successfully without reporting the running home key.
    // Publishing its replacement must wake the same relay, with the same running daemon.
    let bin = physical.join("framework/bin");
    let staged = bin.join("publication-test");
    std::fs::create_dir(&staged).unwrap();
    let relay = staged.join("facade-mcp");
    copy_executable(&binaries.mcp, &relay);
    let old_shell = staged.join("facade");
    let called = home.folder().join("old-shell-called");
    write_executable(
        &old_shell,
        b"#!/bin/sh\n: > \"$PUBLICATION_TEST_CALLED\"\n".as_slice(),
        std::fs::Permissions::from_mode(0o700),
    );
    let mut command = home.command(&relay);
    command
        .env_remove("FACADE_HOME")
        .env("PUBLICATION_TEST_CALLED", &called);
    let scoped_home = &home;
    let reply = std::thread::scope(|scope| {
        let request = scope.spawn(move || {
            McpTestClient::spawn(scoped_home, command).call("list_agents", json!({}))
        });
        assert!(wait_until(LOADED_TIMEOUT, || called.is_file()));
        let published = staged.join("next-facade");
        symlink(bin.join("facade"), &published).unwrap();
        std::fs::rename(published, old_shell).unwrap();
        request.join().unwrap()
    });
    assert_eq!(reply["status"], "success", "{reply}");
    assert_eq!(home.hello_result().unwrap()["pid"], live["pid"]);
}

fn managed_relay(home: &TestHome, name: &str) -> (String, McpTestClient) {
    let started = home.run_facade_ok(&["start", "-d", "--name", name, "fake"]);
    let address = started_ref(&started);
    let (id, _) = address.split_once('@').expect("start gives an address");
    (address.into(), McpTestClient::open_configured(home, id))
}

/// A Guest reads a linked reply using the full receipt from an earlier send.
#[test]
fn a_guest_waits_for_the_reply_to_its_message() {
    let home = TestHome::new("guest-reply");
    std::fs::write(home.path.join("facade.json"), r#"{"yolo":true}"#).unwrap();
    let (ada_address, mut ada) = managed_relay(&home, "ada");
    let ada_address = ada_address.as_str();
    let mut guest = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
    assert_eq!(
        home.list_table().column("Reference"),
        [ada_address],
        "the external connection joins on its first tool call"
    );

    let roster = guest.call("list_agents", json!({}));
    assert_eq!(roster["status"], "success", "{roster}");
    let agents = roster["data"]["agents"].as_array().expect("the agent list");
    assert!(
        agents
            .iter()
            .any(|row| row["type"] == "managed" && row["id"] == ada_address),
        "{roster}"
    );
    let guest_row = agents
        .iter()
        .find(|row| row["type"] == "guest")
        .expect("the external connection is a Guest");
    assert_eq!(guest_row["state"], "online", "{guest_row}");
    let guest_address = guest_row["id"].as_str().expect("the Guest's address");

    let request = "Please check the isolated test project";
    let sent = guest.call(
        "send_message",
        json!({ "to": ada_address, "text": request }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    assert_eq!(sent["data"]["delivery"], "waiting_in_inbox", "{sent}");
    let original = sent["data"]["id"].as_str().expect("the send receipt ID");
    let (inbox_id, _) = original.split_once('@').expect("the full message address");
    let guest_name = guest_row["name"].as_str().expect("the Guest's name");
    let expected = format!("📨 Message {inbox_id} from {guest_name} ({guest_address})\n{request} ");
    assert!(
        wait_until(secs(10), || home.submitted_messages().contains(&expected)),
        "the fake terminal did not accept the Guest's message: {}",
        home.screen(ada_address)
    );
    assert!(sent["data"].get("next").is_none(), "{sent}");
    let unmatched = guest.call(
        "read_messages",
        json!({ "reply_to": original, "timeout_seconds": 1 }),
    );
    assert_eq!(unmatched["status"], "failure", "{unmatched}");
    assert_eq!(unmatched["reason"], "reply_timeout", "{unmatched}");
    assert_eq!(unmatched["data"]["id"], original, "{unmatched}");
    assert!(unmatched["data"].get("delivery").is_none(), "{unmatched}");

    let waiting = guest.send(
        "tools/call",
        json!({
            "name": "read_messages",
            "arguments": { "reply_to": original, "timeout_seconds": 30 },
        }),
    );
    let response = "I checked the isolated test project";
    let replied = ada.call(
        "send_message",
        json!({ "to": guest_address, "text": response, "reply_to": inbox_id }),
    );
    assert_eq!(replied["status"], "success", "{replied}");
    assert_eq!(replied["data"]["delivery"], "waiting_in_inbox", "{replied}");
    let read = guest.tool_answer(waiting);
    assert_eq!(read["status"], "success", "{read}");
    let messages = read["data"]["messages"].as_array().expect("inline replies");
    assert_eq!(messages.len(), 1, "{read}");
    assert_eq!(messages[0]["text"], response, "{read}");
    assert_eq!(messages[0]["from"], ada_address, "{read}");
    let history = guest.call("read_messages", json!({ "last": 10 }));
    assert_eq!(history["data"]["messages"], json!(messages), "{history}");

    let (_, status) = guest.close(secs(20));
    assert!(status.success(), "{status:?}");
    assert!(
        wait_until(secs(10), || !home
            .list_table()
            .column("Reference")
            .contains(&guest_address)),
        "the Guest stayed listed after disconnecting"
    );
}

/// A second relay cannot read or settle a reply addressed to the first Guest.
#[test]
fn a_guest_cannot_fetch_another_guests_pending_reply() {
    let home = TestHome::new("guest-reply-owner");
    let (ada_address, mut ada) = managed_relay(&home, "ada");
    let (ada_id, _) = ada_address.split_once('@').unwrap();
    let mut recipient = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
    let listed = recipient.call("list_agents", json!({}));
    let rows = listed["data"]["agents"].as_array().unwrap();
    let address = rows.iter().find(|row| row["type"] == "guest").unwrap()["id"]
        .as_str()
        .unwrap();
    let (guest_id, _) = address.split_once('@').unwrap();
    let mut other = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
    let joined = other.call("list_agents", json!({}));
    let guests: Vec<_> = joined["data"]["agents"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["type"] == "guest")
        .collect();
    assert_eq!(guests.len(), 2, "{joined}");
    assert!(guests.iter().any(|row| row["id"] == address), "{joined}");
    assert_ne!(guests[0]["id"], guests[1]["id"]);

    let request = recipient.call(
        "send_message",
        json!({
            "to": ada_address, "text": "request from the recipient",
        }),
    );
    assert_eq!(request["status"], "success", "{request}");
    assert_eq!(request["data"]["delivery"], "waiting_in_inbox", "{request}");
    let original = request["data"]["id"].as_str().unwrap();
    let (original_number, machine) = original.split_once('@').unwrap();
    let mut owner_history = Value::Null;
    assert!(
        wait_until(secs(10), || {
            owner_history = ada.call("read_messages", json!({ "last": 10 }));
            owner_history["data"]["messages"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
        }),
        "{owner_history}"
    );
    assert_eq!(owner_history["status"], "success", "{owner_history}");
    let owner_inbox = owner_history["data"]["messages"].as_array().unwrap();
    assert_eq!(owner_inbox.len(), 1, "{owner_history}");
    assert_eq!(owner_inbox[0]["id"], original_number, "{owner_history}");
    assert_eq!(owner_inbox[0]["from"], address, "{owner_history}");
    assert_eq!(
        owner_inbox[0]["text"], "request from the recipient",
        "{owner_history}"
    );
    let owner_unread = ada.call("read_messages", json!({}));
    assert_eq!(owner_unread["status"], "success", "{owner_unread}");
    assert_eq!(
        owner_unread["data"]["messages"],
        json!([]),
        "{owner_unread}"
    );
    let reply = "reply for the recipient only";
    let pending = ada.send(
        "tools/call",
        json!({
            "name": "send_message",
            "arguments": {
                "to": address, "text": reply, "reply_to": original,
            },
        }),
    );
    let mut wire = connect(&home);
    let posted = format!("#{ada_id} sent ");
    let target = format!(" to #{guest_id}");
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            let log = wire.call_ok("daemon.log", json!({}));
            log["lines"].as_array().unwrap().iter().any(|line| {
                line.as_str()
                    .is_some_and(|line| line.contains(&posted) && line.contains(&target))
            })
        }),
        "the reply was never posted to the intended Guest"
    );

    let filter = json!({ "reply_to": original });
    let wrong = other.call("read_messages", filter.clone());
    assert_eq!(wrong["status"], "success", "{wrong}");
    assert_eq!(wrong["data"]["messages"], json!([]), "{wrong}");

    let read = recipient.call("read_messages", filter);
    assert_eq!(read["status"], "success", "{read}");
    let messages = read["data"]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1, "{read}");
    assert_eq!(messages[0]["text"], reply, "{read}");
    assert_eq!(messages[0]["from"], ada_address, "{read}");
    assert_eq!(messages[0]["reply_to"], original_number, "{read}");
    let sent = ada.tool_answer(pending);
    assert_eq!(sent["status"], "success", "{sent}");
    assert_eq!(sent["data"]["delivery"], "waiting_in_inbox", "{sent}");
    let number = messages[0]["id"].as_str().unwrap();
    assert_eq!(sent["data"]["id"], format!("{number}@{machine}"), "{sent}");
    let settled = recipient.call("read_messages", json!({ "reply_to": original }));
    assert_eq!(settled["status"], "success", "{settled}");
    // The reply filter can read the same retained record. It is no longer unread.
    assert_eq!(
        settled["data"]["messages"], read["data"]["messages"],
        "{settled}"
    );
    let unread = recipient.call("read_messages", json!({}));
    assert_eq!(unread["status"], "success", "{unread}");
    assert_eq!(unread["data"]["messages"], json!([]), "{unread}");
    let history = other.call("read_messages", json!({ "last": 10 }));
    assert_eq!(history["status"], "success", "{history}");
    assert_eq!(history["data"]["messages"], json!([]), "{history}");
}

/// With YOLO off, a Guest starts and can reach a child but cannot reach a separate creation tree.
#[test]
fn a_guest_with_yolo_off_sees_the_agent_it_started() {
    let home = TestHome::new("guest-tree");
    std::fs::write(home.path.join("facade.json"), r#"{"yolo":false}"#).unwrap();
    let outside = home.run_facade_ok(&["start", "-d", "--name", "outside", "fake"]);
    let mut guest = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
    let work = home.project.to_str().expect("the isolated project path");
    let started = guest.call(
        "start_agent",
        json!({ "cli": "fake", "name": "helper", "folder": work }),
    );
    assert_eq!(started["status"], "success", "{started}");

    let roster = guest.call("list_agents", json!({}));
    assert_eq!(roster["status"], "success", "{roster}");
    let agents = roster["data"]["agents"].as_array().expect("the agent list");
    assert!(
        agents.iter().all(|row| row["id"] != started_ref(&outside)),
        "{roster}"
    );
    let helper = agents
        .iter()
        .find(|row| row["name"] == "helper")
        .expect("the Guest lists its own child");
    assert_eq!(helper["type"], "managed", "{helper}");
    let screen = guest.call("read_screen", json!({ "agent": helper["id"] }));
    assert_eq!(screen["status"], "success", "{screen}");
    let refused = guest.call("read_screen", json!({ "agent": "outside" }));
    assert_eq!(refused["reason"], "refused", "{refused}");
    assert!(!refused.to_string().contains(outside.trim()), "{refused}");
}

/// An external client can read long messages from the result and follow the returned cursor.
#[test]
fn guest_history_keeps_long_messages_inline_across_pages() {
    let home = TestHome::new("guest-pages");
    let (_, mut sender) = managed_relay(&home, "ada");
    let mut guest = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
    let roster = guest.call("list_agents", json!({}));
    let guest_id = roster["data"]["agents"]
        .as_array()
        .expect("the roster")
        .iter()
        .find(|row| row["type"] == "guest")
        .expect("the external connection is listed")["id"]
        .as_str()
        .expect("the Guest address");
    let texts: Vec<String> = (1..=3)
        .map(|number| format!("Message {number} {}", "x".repeat(4_500)))
        .collect();
    for text in &texts {
        let pending = sender.send(
            "tools/call",
            json!({
                "name": "send_message",
                "arguments": { "to": guest_id, "text": text },
            }),
        );
        let read = guest.call("read_messages", json!({ "timeout_seconds": 30 }));
        assert_eq!(read["status"], "success", "{read}");
        assert_eq!(read["data"]["messages"][0]["text"], text.as_str(), "{read}");
        let sent = sender.tool_answer(pending);
        assert_eq!(sent["status"], "success", "{sent}");
        assert_eq!(sent["data"]["delivery"], "waiting_in_inbox", "{sent}");
    }

    let mut query = json!({ "last": texts.len() });
    for (index, text) in texts.iter().enumerate() {
        let read = guest.call("read_messages", query);
        assert_eq!(read["status"], "success", "{read}");
        let page = read["data"]["messages"]
            .as_array()
            .expect("inline messages");
        assert_eq!(
            page.len(),
            1,
            "two complete messages exceed the page target"
        );
        assert_eq!(page[0]["text"], text.as_str());
        assert!(read["data"].get("file").is_none());
        let cursor = &read["data"]["next_cursor"];
        if index + 1 < texts.len() {
            query = json!({ "after": cursor.as_str().expect("the next page cursor") });
        } else {
            assert!(cursor.is_null(), "the last page has no continuation");
            break;
        }
    }
}

/// The full active roster remains readable by an MCP client without access to the daemon's files.
#[test]
fn a_large_roster_matches_the_protocol_and_shell_rosters_inline() {
    let home = TestHome::new("large-roster");
    let (_, mut observer) = managed_relay(&home, "observer");
    let guests: Vec<_> = (0..56)
        .map(|_| {
            let mut guest = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
            let joined = guest.call("read_messages", json!({}));
            assert_eq!(joined["status"], "success", "{joined}");
            guest
        })
        .collect();

    let roster = home.agent_list();
    let mut rows = roster["agents"].as_array().expect("the v1 roster").clone();
    let table = home.list_table();
    assert_eq!(
        table.column("Reference"),
        rows.iter()
            .map(|row| row["address"].as_str().unwrap())
            .collect::<Vec<_>>()
    );
    for row in &mut rows {
        let row = row.as_object_mut().unwrap();
        row.shift_remove("reference");
        let address = row.shift_remove("address").unwrap();
        row.insert("id".into(), address);
    }
    assert_eq!(rows.len(), guests.len() + 1);
    assert!(
        facade_scenarios::serde_json::to_string(&rows)
            .unwrap()
            .chars()
            .count()
            > 8_000,
        "the fixture crosses the old threshold for file results"
    );
    let mcp = observer.call("list_agents", json!({}));
    assert_eq!(mcp["status"], "success", "{mcp}");
    assert!(mcp["data"].get("file").is_none(), "{mcp}");
    assert_eq!(mcp["data"]["agents"], json!(rows));
}

/// A guest's server serves whatever its variables and words: a variable that is not UTF-8, which
/// JSON cannot carry, is left out of the environment it joins with, and a word that is not UTF-8
/// is left aside. Each joins as a Guest at its first tool call.
#[cfg(unix)]
#[test]
fn a_guest_server_with_a_variable_or_a_word_that_is_not_utf8_serves() {
    use std::os::unix::ffi::OsStrExt;
    let home = TestHome::new("notutf8server");
    connect(&home);
    let not_utf8 = std::ffi::OsStr::from_bytes(b"caf\xe9");
    let server = |session: &str, word: Option<&std::ffi::OsStr>| {
        let mut command = home.command(&test_binaries().mcp);
        command
            .args(["--guest", "claude"])
            .args(word)
            .env("CLAUDE_CODE_SESSION_ID", session)
            .env("PATH", home.path_with_test_programs());
        if word.is_none() {
            command.env("NOT_UTF8", not_utf8);
        }
        McpTestClient::spawn(&home, command)
    };
    let mut with_variable = server("c1", None);
    let listed = with_variable.call("list_agents", json!({}));
    assert_eq!(listed["status"], "success", "{listed}");
    assert_eq!(guest_rows(&home).len(), 1, "the first server joined");
    let mut with_word = server("c2", Some(not_utf8));
    let listed = with_word.call("list_agents", json!({}));
    assert_eq!(listed["status"], "success", "{listed}");
    assert_eq!(guest_rows(&home).len(), 2, "the second server joined");
}

fn inspected(home: &TestHome, agent: &str) -> Value {
    home.inspect_agent(agent)["agent"].clone()
}

/// A session nested in a Facade Framework run of its own CLI, as `claude -p` that the run's model starts,
/// inherits the run's `FACADE_AGENT` and runs the CLI's own `facade-mcp` entry with a session of its
/// own: on all six CLIs it is a Guest of its own, and the run stays the run.
#[test]
fn a_session_nested_in_a_run_of_its_own_cli_is_a_guest_of_its_own() {
    let home = TestHome::new("nested");
    connect(&home);
    let folder = home.project.parent().unwrap().to_path_buf();
    let bin = folder.join("bin");
    // Only the test's stand-ins and the system's folders: no CLI installed for the person.
    let path = format!("{}{PATH_SEPARATOR}{}", bin.display(), SYSTEM_PATH.as_str());
    let tools = |server: &mut McpTestClient| {
        server.request("tools/list", json!({}))["result"]["tools"]
            .as_array()
            .map_or(0, Vec::len)
    };
    // Each CLI, and the variable that names its current session to its own processes.
    let clis = [
        ("claude", "CLAUDE_CODE_SESSION_ID"),
        ("codex", "CODEX_SESSION_ID"),
        ("opencode", "OPENCODE_SESSION_ID"),
        ("pi", "PI_SESSION_ID"),
        ("muse", "MUSE_SESSION_ID"),
        ("agy", "ANTIGRAVITY_CONVERSATION_ID"),
    ];
    for (index, (cli, variable)) in clis.into_iter().enumerate() {
        stand_in(&bin, cli, &folder.join(format!("{cli}.argv")));
        let name = format!("{cli}run");
        let started = home
            .facade_in_an_empty_home()
            .env("PATH", &path)
            .args(["start", "-d", "--name", &name, cli])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            started.status.success(),
            "{cli}: {}{}",
            stdout(&started),
            stderr(&started)
        );
        let address = started_ref(&stdout(&started)).to_string();
        let run = started_id(&stdout(&started));
        // A run's session is reported as its CLI names it: a UUID here.
        let (own, nested) = (
            format!("0000000{index}-0000-4000-8000-000000000001"),
            format!("0000000{index}-0000-4000-8000-000000000002"),
        );
        report_session(&home, &run, &own, None);
        assert!(
            wait_until(secs(10), || inspected(&home, &address)["session"] == own),
            "{cli}: {}",
            inspected(&home, &address)
        );
        let meta = json!({
            "sessionId": nested, "ai.opencode/sessionID": nested,
            "antigravity.google/root_conversation_id": nested,
        });
        let mut server =
            McpTestClient::open_guest(&home, cli, &[("FACADE_AGENT", &run), (variable, &nested)]);
        assert_eq!(
            server.initialized()["result"]["instructions"],
            facade_base::texts::instructions::for_connection(),
            "{cli}: the nested session receives the Guest instructions"
        );
        assert_eq!(tools(&mut server), 8, "{cli}: the nested session's server");
        let listed = server.call_in("list_agents", json!({}), meta);
        assert_eq!(listed["status"], "success", "{cli}: {listed}");
        assert_eq!(
            guest_rows(&home).len(),
            1,
            "{cli}: the nested session is a Guest of its own"
        );
        assert_eq!(
            inspected(&home, &address)["type"],
            "managed",
            "{cli}: the run stays the run"
        );
        let (_, status) = server.close(secs(20));
        assert!(status.success(), "{cli}: {status:?}");
        assert!(
            wait_until(secs(10), || guest_rows(&home).is_empty()),
            "{cli}: the Guest stayed after its relay ended"
        );
    }
}

/// The environment of the process `pid` names, as the system has it.
fn environment_of(pid: u32) -> std::collections::BTreeMap<String, String> {
    let birth = facade_base::process::birth(pid)
        .unwrap()
        .expect("the process runs");
    let identity = facade_base::process::ProcessIdentity { pid, birth };
    facade_base::process::environment(&identity)
        .unwrap()
        .expect("its environment")
}

/// An agent a Guest starts gets none of the CLIs' session variables of the Guest's environment, and
/// a `facade` command in its terminal acts as the command line: its message is the command line's,
/// not the Guest's.
#[test]
fn a_started_agent_s_commands_act_for_it_not_for_the_guest_that_started_it() {
    let home = TestHome::new("guestinherit");
    let host = home.start_named_fake("host", &[]);
    let facade = sh_path(&test_binaries().facade);
    // The whole names of the session variables the Guest's relay is given below, so that
    // another variable that only contains the text, such as FACADE_TEST_SESSION_IDLE_MS, is not
    // counted.
    let script = format!(
        "env | grep -cE '^(OPENCODE_SESSION_ID|CLAUDE_CODE_SESSION_ID)='; echo STARTED; read go; \
         {facade} send {} from-the-helper; sleep 60",
        host.address
    );
    // The helper is a custom program whose entry gives it the script.
    home.add_custom_cli_with("helper-sh", &shell(), &["-c", &script]);
    let mut guest = McpTestClient::spawn(&home, {
        let mut relay = home.command(&test_binaries().mcp);
        relay
            .env("OPENCODE_SESSION_ID", "ses_guest")
            .env("CLAUDE_CODE_SESSION_ID", "c-x");
        relay
    });
    let started = guest.call(
        "start_agent",
        json!({ "name": "helper", "cli": "helper-sh", "folder": home.project }),
    );
    assert_eq!(started["status"], "success", "{started}");
    let helper = started["data"]["id"].as_str().unwrap().to_string();
    assert!(
        wait_for_screen_text(&home, &helper, "STARTED"),
        "{}",
        home.screen(&helper)
    );
    assert!(
        home.screen(&helper).starts_with("0\n"),
        "the helper kept a session variable: {}",
        home.screen(&helper)
    );
    home.run_facade_ok(&["type", &helper, "--key", "Enter"]);
    assert!(
        wait_until(secs(10), || !home.submitted_messages().is_empty()),
        "no message reached the host: {}",
        home.screen(&helper)
    );
    assert_eq!(
        home.submitted_messages(),
        ["📨 Message m1 from command line\nfrom-the-helper "],
        "the message is the command line's, not the Guest's"
    );
}

/// A Guest's model starts an agent with `start_agent`, which runs with the environment the Guest's
/// connection came with: its `facade-mcp`'s (PM 32).
#[test]
fn a_guest_starts_an_agent_with_its_cli_s_environment() {
    let home = TestHome::new("gueststart");
    let mut guest = McpTestClient::spawn(&home, {
        let mut relay = home.command(&test_binaries().mcp);
        relay.env("GUEST_MARK", "server");
        relay
    });
    let started = guest.call(
        "start_agent",
        json!({ "name": "first", "cli": "fake", "folder": home.project }),
    );
    assert_eq!(started["status"], "success", "{started}");
    let pid = home.agent_from_watch("first").expect("the agent is listed")["pid"]
        .as_u64()
        .expect("a pid") as u32;
    assert_eq!(
        environment_of(pid).get("GUEST_MARK").map(String::as_str),
        Some("server")
    );
}

/// The Guests of the active daemon roster.
fn guest_rows(home: &TestHome) -> Vec<Value> {
    let listed = home.agent_list();
    listed["agents"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|agent| agent["type"] == "guest")
        .cloned()
        .collect()
}

/// A `facade-mcp` outside any Facade Framework run, as an MCP client that is none of the CLIs runs it. It is
/// a Guest from its first tool call, and listed from then on. Returns it and its roster row.
fn member(home: &TestHome) -> (McpTestClient, Value) {
    let mut member = McpTestClient::spawn(home, home.command(&test_binaries().mcp));
    assert!(
        guest_rows(home).is_empty(),
        "a connection is listed only once it calls a tool"
    );
    let listed = member.call("list_agents", json!({}));
    assert_eq!(listed["status"], "success", "{listed}");
    let rows = guest_rows(home);
    assert_eq!(rows.len(), 1, "{rows:?}");
    (member, rows[0].clone())
}

/// Any MCP client becomes a Guest at its first tool call: it is listed while its connection
/// lasts, takes the message sent to it with `read_messages`, which delivers it, and leaves with its
/// relay.
#[test]
fn an_mcp_client_joins_as_a_member_reads_its_messages_and_leaves_with_its_relay() {
    let home = TestHome::new("member");
    let ada = home.start_named_fake("ada", &[]);
    let (mut member, record) = member(&home);
    let address = record["address"].as_str().unwrap().to_string();
    let mut sender = McpTestClient::open(&home, &ada.id);
    let sending = sender.send(
        "tools/call",
        json!({
            "name": "send_message",
            "arguments": { "to": address, "text": "for the member" },
        }),
    );
    let read = member.call("read_messages", json!({ "timeout_seconds": 30 }));
    assert_eq!(
        read["data"]["messages"][0]["text"], "for the member",
        "{read}"
    );
    let sent = sender.tool_answer(sending);
    assert_eq!(sent["status"], "success", "{sent}");
    assert_eq!(sent["data"]["delivery"], "waiting_in_inbox", "{sent}");
    let (_, status) = member.close(secs(20));
    assert!(status.success(), "{status:?}");
    assert!(
        wait_until(secs(10), || guest_rows(&home).is_empty()),
        "the Guest stayed after its relay ended: {}",
        home.run_facade_ok(&["list"])
    );
}

/// SEC-26. If the relay disconnects while a Guest joins, the Guest must be absent from both the
/// daemon's list and the client's view of it.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the test gates of debug builds")]
fn a_guest_that_disconnects_while_it_joins_does_not_stay_listed() {
    for gate in ["before-guest-registration", "before-guest-announcement"] {
        let home = TestHome::new("guestjoining");
        home.start_facade_with(&[("FACADE_TEST_GATES", gate)]);
        let mut wire = connect(&home);
        let watching = wire.request("watch", json!({ "topic": "agents", "args": {} }));
        let watch = watching["result"]["watch"].as_u64().expect("a watch ID");
        let mut relay = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
        relay.send(
            "tools/call",
            json!({ "name": "list_agents", "arguments": {} }),
        );
        home.wait_for_gate(gate);
        assert_eq!(
            guest_rows(&home).len(),
            1,
            "{gate}: expected the Guest to be joining"
        );
        // Kill the relay. Let the join finish once the daemon has handled the disconnect.
        drop(relay);
        home.wait_for_gate("relay-disconnected");
        home.release_gate(gate);
        assert!(
            wait_until(LOADED_TIMEOUT, || guest_rows(&home).is_empty()),
            "{gate}: the daemon still lists {:?}",
            guest_rows(&home)
        );
        // The next Guest joins only after the first join finishes. By the time the watch shows the
        // next Guest, it has received any late `updated` change for the first one.
        let (_next, row) = member(&home);
        let shown = || {
            let mut ids = std::collections::BTreeSet::new();
            for sent in wire.changes(watch) {
                let change = &sent["change"];
                if change["kind"] == "removed" {
                    ids.remove(&change["agent_id"].to_string());
                } else {
                    ids.insert(change["agent"]["reference"]["agent_id"].to_string());
                }
            }
            ids
        };
        let expected = std::collections::BTreeSet::from([row["reference"]["agent_id"].to_string()]);
        assert!(
            wait_until(LOADED_TIMEOUT, || shown() == expected),
            "{gate}: the watch shows {:?} but should show {expected:?}",
            shown()
        );
    }
}

/// MCP-4. A relay reconnects while its Guest is still listed. The Guest ends while a call on the
/// new connection waits for another relay to finish joining. The daemon must refuse the call and
/// must not create a second Guest for the relay.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the test gates of debug builds")]
fn a_relay_that_reconnects_does_not_join_as_a_second_guest() {
    let home = TestHome::new("guestreconnect");
    let gate = "before-guest-registration";
    // Let the first Guest register without waiting at the gate.
    home.fault(&format!("release-{gate}"), "");
    home.start_facade_with(&[("FACADE_TEST_GATES", gate)]);
    // The test process acts as the relay on both connections.
    let mut lost = McpTestClient::relay(&home, &[], &[]);
    let listed = lost.call("list_agents", json!({}));
    assert_eq!(listed["status"], "success", "{listed}");
    let mut again = DaemonTestClient::open(&home);
    let hello = again.request(
        "hello",
        json!({ "relay": 1, "args": [], "env": {}, "cwd": home.path, "reconnect": true }),
    );
    assert_eq!(hello["result"]["relay"], 1, "{hello}");

    // Pause another relay's join at the gate so the call on the new connection has to wait.
    for marker in ["release", "reached"] {
        std::fs::remove_file(home.path.join(format!("framework/{marker}-{gate}"))).unwrap();
    }
    let list = json!({ "name": "list_agents", "arguments": {} });
    let mut other = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
    let joining = other.send("tools/call", list.clone());
    home.wait_for_gate(gate);
    // Remove the marker left by earlier joins. When it reappears, the daemon has found the relay's
    // Guest for the call on the new connection and is about to wait for the other relay to finish
    // joining.
    let requested = "guest-join-requested";
    std::fs::remove_file(home.path.join(format!("framework/reached-{requested}"))).unwrap();
    let call = again.send("tools/call", list);
    home.wait_for_gate(requested);
    drop(lost);
    home.wait_for_gate("relay-disconnected");
    home.release_gate(gate);

    let refused = again
        .wait_for_response(call, LOADED_TIMEOUT)
        .expect("the daemon did not answer the call");
    let refused = &refused["result"]["structuredContent"];
    assert_eq!(refused["reason"], "refused", "{refused}");
    let joined = other.tool_answer(joining);
    assert_eq!(joined["status"], "success", "{joined}");
    let rows = guest_rows(&home);
    assert_eq!(rows.len(), 1, "{rows:?}");
}

/// SEC-19: a relay that presents a run credential no run holds is never taken for a Guest. Its
/// MCP handshake and tool list answer as a Guest's do, but every tool call is refused with the
/// reason and nothing joins the roster; the daemon logs the refusal once, without the credential.
/// MCP-2: A relay without a credential still gets the Guest instructions and joins as a Guest.
#[test]
fn a_relay_whose_run_credential_matches_no_run_is_refused_and_never_a_guest() {
    let home = TestHome::new("stale-credential");
    home.start_named_fake("ada", &[]);
    let credential = "5eed".repeat(16);
    let mut command = home.command(&test_binaries().mcp);
    command.args(["--run-credential", &credential]);
    let mut stale = McpTestClient::spawn(&home, command);
    let initialized = stale.initialized();
    assert!(
        initialized["result"]["instructions"].is_string(),
        "{initialized}"
    );
    let tools = stale.request("tools/list", json!({}));
    assert_eq!(
        tools["result"]["tools"].as_array().map(Vec::len),
        Some(8),
        "{tools}"
    );
    for _ in 0..2 {
        let refused = stale.call("list_agents", json!({}));
        assert_eq!(
            (&refused["status"], &refused["reason"]),
            (&json!("failure"), &json!("refused")),
            "{refused}"
        );
        assert!(
            refused["message"]
                .as_str()
                .unwrap()
                .starts_with("This relay credential matches no run"),
            "{refused}"
        );
    }
    assert!(guest_rows(&home).is_empty(), "{:?}", guest_rows(&home));
    let log = home.daemon_log();
    assert_eq!(
        log.matches("presented a run credential that matches no run")
            .count(),
        1,
        "{log}"
    );
    assert!(
        !log.contains(&credential),
        "the log keeps the credential out"
    );
    let (guest, joined) = member(&home);
    assert_eq!(
        guest.initialized()["result"]["instructions"],
        facade_base::texts::instructions::for_connection()
    );
    assert_eq!(joined["type"], "guest", "{joined}");
}

/// A recipient leaving before it reads sends a failure notice with the original number.
#[test]
fn a_guest_leaving_before_read_keeps_the_admitted_message_id() {
    use rusqlite::{Connection, OpenFlags, OptionalExtension};

    let home = TestHome::new("guest-leaves");
    std::fs::write(home.path.join("facade.json"), r#"{"yolo":true}"#).unwrap();
    let (mut sender, sender_row) = member(&home);
    let mut recipient = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
    let listed = recipient.call("list_agents", json!({}));
    assert_eq!(listed["status"], "success", "{listed}");
    let guests = guest_rows(&home);
    assert_eq!(guests.len(), 2, "{guests:?}");
    let recipient_row = guests
        .iter()
        .find(|row| row["reference"] != sender_row["reference"])
        .expect("the other Guest");
    let address = recipient_row["address"].as_str().unwrap();
    let recipient_id = recipient_row["reference"]["agent_id"].as_str().unwrap();

    let text = "Waiting for the Guest to read";
    let send = sender.send(
        "tools/call",
        json!({
            "name": "send_message",
            "arguments": { "to": address, "text": text },
        }),
    );
    let db = Connection::open_with_flags(
        home.path.join("framework/facade.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let mut number = None;
    assert!(wait_until(secs(10), || {
        number = db
            .query_row(
                "SELECT number FROM messages WHERE \"to\" = ?1 AND text = ?2 AND status = 'pending'",
                [recipient_id, text],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .unwrap();
        number.is_some()
    }));
    let expected_number = format!("m{}", number.unwrap());
    drop(db);
    let (_, closed) = recipient.close(secs(10));
    assert!(closed.success(), "{closed:?}");

    let sent = sender.tool_answer(send);
    assert_eq!(sent["status"], "success", "{sent}");
    let admit = sent["data"]["id"].as_str().unwrap();
    assert_eq!(admit.split_once('@').unwrap().0, expected_number, "{sent}");
    let ended = sender.call("read_messages", json!({ "timeout_seconds": 30 }));
    let notices = ended["data"]["messages"]
        .as_array()
        .expect("failed delivery notice");
    assert_eq!(notices.len(), 1, "{ended}");
    assert_eq!(notices[0]["from"], "facade", "{ended}");
    let notice = notices[0]["text"].as_str().expect("delivery failure text");
    // The Guest is in no list any more, but the title still has its name. It had no screen to read.
    let to = format!("{} ({address})", recipient_row["name"].as_str().unwrap());
    assert!(
        says_not_delivered(notice, admit, &to) && !notice.contains("read_screen"),
        "{notice}"
    );
}

/// A Guest outlasts the daemon: its relay reconnects to the next daemon, which knows it by the same
/// address, and a message sent to it across the restart reaches it once it reads.
#[test]
fn a_member_and_what_waits_for_it_outlast_a_daemon_restart() {
    let home = TestHome::new("memberkept");
    let ada = home.start_named_fake("ada", &[]);
    let (mut member, record) = member(&home);
    let address = record["address"].as_str().unwrap().to_string();
    let mut sender = McpTestClient::open(&home, &ada.id);
    let sending = sender.send(
        "tools/call",
        json!({
            "name": "send_message",
            "arguments": {
                "to": address, "text": "kept for the member",
            },
        }),
    );
    let (guest_id, _) = address.split_once('@').expect("the Guest address");
    assert!(
        wait_until(secs(10), || waiting_for(&home, guest_id) == 1),
        "the send must be saved before the daemon exits"
    );
    let old = home.kill_daemon();
    assert!(
        home.wait_for_daemon_after(old, secs(10)).is_some(),
        "no daemon took over"
    );
    let read = member.call("read_messages", json!({ "timeout_seconds": 30 }));
    assert_eq!(
        read["data"]["messages"][0]["text"], "kept for the member",
        "{read}"
    );
    assert_eq!(read["data"]["messages"].as_array().map(Vec::len), Some(1));
    let sent = sender.tool_answer(sending);
    assert_eq!(sent["status"], "success", "{sent}");
    // The send was in flight when the daemon exited, so its answer comes from the next daemon once
    // the sender's relay reconnects. That can be after the member's read, which makes it
    // read_by_recipient; both states are true at the moment of the answer.
    assert!(
        ["waiting_in_inbox", "read_by_recipient"]
            .contains(&sent["data"]["delivery"].as_str().unwrap_or_default()),
        "{sent}"
    );
    let kept = guest_rows(&home);
    assert_eq!(
        kept.iter().map(|row| &row["address"]).collect::<Vec<_>>(),
        [&json!(address)],
        "{kept:?}"
    );
}

/// Recovering a Guest's delivery keeps its saved deadline and message number.
#[test]
fn a_guest_s_unread_delivery_times_out_after_daemon_restart() {
    let home = TestHome::new("member-deadline");
    let ada = home.start_named_fake("ada", &[]);
    let (mut member, record) = member(&home);
    let address = record["address"].as_str().expect("the Guest address");
    let (guest_id, machine) = address.split_once('@').expect("the Guest ID");
    let mut sender = McpTestClient::open(&home, &ada.id);
    let sending = sender.send(
        "tools/call",
        json!({
            "name": "send_message",
            "arguments": {
                "to": address, "text": "the member does not read this in time",
            },
        }),
    );
    assert!(
        wait_until(secs(10), || waiting_for(&home, guest_id) == 1),
        "the send must be saved before the daemon exits"
    );
    let old = home.kill_daemon();
    assert!(
        home.wait_for_daemon_after(old, secs(10)).is_some(),
        "no daemon took over"
    );
    let sent = sender.tool_answer(sending);
    assert_eq!(sent["status"], "success", "{sent}");
    assert_eq!(sent["data"]["id"], format!("m1@{machine}"), "{sent}");
    assert!(
        wait_until(secs(35), || waiting_for(&home, guest_id) == 0),
        "the recovered Guest message stayed past its deadline"
    );
    let read = member.call("read_messages", json!({}));
    assert_eq!(read["data"]["messages"], json!([]), "{read}");
}

/// A read delivers only the messages it returns: `last` takes the newest of the inbox, and the rest
/// wait to be read; a read that fills a page says where the next one starts, and what it did not
/// return is still unread.
#[test]
fn a_read_delivers_only_what_it_returns_and_last_is_the_newest() {
    let home = TestHome::new("memberread");
    let ada = home.start_named_fake("ada", &[]);
    let (mut member, record) = member(&home);
    let address = record["address"].as_str().unwrap().to_string();
    let id = address.split_once('@').unwrap().0.to_string();
    let mut sender = McpTestClient::open(&home, &ada.id);
    let text = |n: u32| {
        if matches!(n, 4 | 5) {
            format!("message {n} {}", "x".repeat(4_500))
        } else {
            format!("message {n}")
        }
    };
    // Sends the messages one by one, each once the one before waits in the inbox, so that the
    // inbox has them in this order. Returns the calls with their admission receipts.
    let mut send = |numbers: std::ops::RangeInclusive<u32>| -> Vec<u64> {
        numbers
            .map(|n| {
                let waiting = waiting_for(&home, &id);
                let arguments = json!({
                    "to": address, "text": text(n),
                });
                let call = sender.send(
                    "tools/call",
                    json!({ "name": "send_message", "arguments": arguments }),
                );
                assert!(
                    wait_until(secs(10), || waiting_for(&home, &id) == waiting + 1),
                    "message {n} does not wait for the Guest"
                );
                call
            })
            .collect()
    };
    let mut read = |arguments: Value| {
        let read = member.call("read_messages", arguments);
        assert_eq!(read["status"], "success", "{read}");
        assert!(read["data"].get("next").is_none(), "{read}");
        let texts: Vec<String> = read["data"]["messages"]
            .as_array()
            .expect("inline messages")
            .iter()
            .map(|message| message["text"].as_str().unwrap().to_string())
            .collect();
        (texts, read["data"].get("next_cursor").cloned())
    };
    let numbered =
        |numbers: std::ops::RangeInclusive<u32>| -> Vec<String> { numbers.map(text).collect() };

    let first = send(1..=3);
    assert_eq!(read(json!({ "last": 1 })), (numbered(3..=3), None));
    assert_eq!(
        read(json!({})),
        (numbered(1..=2), None),
        "the older two wait"
    );
    assert_eq!(read(json!({})), (Vec::new(), None));

    let second = send(4..=5);
    let (page, next) = read(json!({}));
    assert_eq!(page, numbered(4..=4), "two long messages exceed a page");
    let next = next.expect("a cursor for the next page");
    assert_eq!(
        read(json!({ "after": next })),
        (numbered(5..=5), None),
        "what the first page did not return was not delivered"
    );
    for call in first.into_iter().chain(second) {
        let sent = sender.tool_answer(call);
        assert_eq!(sent["status"], "success", "{sent}");
        assert_eq!(sent["data"]["delivery"], "waiting_in_inbox", "{sent}");
    }
}

/// How many messages wait in agent `id`'s inbox, as the store keeps them. A Guest's waiting
/// messages show through the protocol only as it reads them, which delivers them.
fn waiting_for(home: &TestHome, id: &str) -> i64 {
    let connection = rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    connection
        .query_row(
            "SELECT count(*) FROM messages WHERE \"to\" = ?1 AND status = 'pending'",
            [id],
            |row| row.get(0),
        )
        .unwrap()
}
