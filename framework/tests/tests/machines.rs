//! Machine connections through the Facade Framework command and its SSH transport.

use std::ffi::OsString;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::process::{Child, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use facade_base::files::real_path;
use facade_base::process::ProcessIdentity;
use facade_base::ssh::{SshMode, decode_home_hex, machine_ssh_args};
use facade_scenarios::serde_json::{self, Value, json};
use facade_scenarios::*;

/// Stdio accepts a machine introduction as its first frame before opening the local daemon.
#[test]
fn machine_serve_passes_only_machine_hello_to_the_daemon() {
    let home = TestHome::new("machinefirst");
    let hello = |params| json!({ "jsonrpc": "2.0", "id": 1, "method": "hello", "params": params });
    let machine = json!({
        "kind": "machine", "api_versions": [1], "build": "test",
        "machine": {
            "machine_id": "67cafe12-9a12-4b73-8e9f-cc2d44289832",
            "boot_id": "833b79e1-0fca-44f9-b480-1d8072f3d975", "name": "peer",
        },
    });
    let valid = hello(machine.clone());
    let mut relay = machine;
    relay["relay"] = json!({});
    let serve = |input: String, no_start| {
        let mut command = home.command(&test_binaries().facade);
        command.args(["machine", "serve"]);
        if no_start {
            command.arg("--no-start");
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        child.wait_with_output().unwrap()
    };
    for first in [
        hello(json!({ "kind": "terminal", "api_versions": [1], "build": "test" })),
        hello(json!({ "kind": "machine", "api_versions": [1], "build": "test" })),
        hello(relay),
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "call",
            "params": { "op": "machine.list", "args": {} },
        }),
    ] {
        // A valid introduction in the second frame must not start a session.
        let output = serve(format!("{first}\n{valid}\n"), false);
        for line in stdout(&output).lines() {
            let reply: Value = serde_json::from_str(line).unwrap();
            assert!(reply.get("result").is_none(), "{first}: {reply}");
        }
        assert!(
            !home.path.join("framework").exists(),
            "{first}: daemon started"
        );
    }

    let passive = serve(format!("{valid}\n"), true);
    assert_eq!(passive.status.code(), Some(3), "{passive:?}");
    assert!(passive.stdout.is_empty(), "{passive:?}");
    assert!(
        !home.path.join("framework").exists(),
        "the passive entry opened a daemon"
    );

    // A valid introduction reaches the actual daemon and selects the API version.
    let output = serve(format!("{valid}\n"), false);
    assert!(output.status.success(), "{}", stderr(&output));
    let first = stdout(&output);
    let reply: Value =
        serde_json::from_str(first.lines().next().expect("the machine hello reply")).unwrap();
    assert_eq!(reply["id"], valid["id"], "{reply}");
    assert_eq!(reply["result"]["api_version"], 1, "{reply}");
    assert!(reply["result"]["machine"]["boot_id"].is_string(), "{reply}");
}

#[test]
fn machine_serve_refuses_invalid_v1_offers_before_opening_the_daemon() {
    let home = TestHome::new("machine-v1-offer");
    let introduction = json!({
        "kind": "machine", "build": "test",
        "machine": {
            "machine_id": "67cafe12-9a12-4b73-8e9f-cc2d44289832",
            "boot_id": "833b79e1-0fca-44f9-b480-1d8072f3d975",
            "name": "peer",
        },
    });
    let hello = |id, offer: Value| {
        let mut params = introduction.clone();
        params
            .as_object_mut()
            .unwrap()
            .extend(offer.as_object().unwrap().clone());
        json!({ "jsonrpc": "2.0", "id": id, "method": "hello", "params": params })
    };
    let continuation = hello(18, json!({ "api_versions": [1] }));
    let invalid = json!({
        "code": -32602,
        "message": "Provide hello.params.api_versions as a non-empty array of positive integers. Use a Facade API v1 build.",
        "data": { "reason": "invalid_argument" },
    });
    let disjoint = json!({
        "code": -32000,
        "message": "No common daemon API version.",
        "data": { "reason": "protocol_incompatible", "details": { "supported_api_versions": [1] } },
    });
    let cases = [
        (json!({}), &invalid),
        (json!({ "protocol": [3, 3] }), &invalid),
        (json!({ "api_versions": null }), &invalid),
        (json!({ "api_versions": [] }), &invalid),
        (json!({ "api_versions": "1" }), &invalid),
        (json!({ "api_versions": [0] }), &invalid),
        (json!({ "api_versions": [2] }), &disjoint),
    ];
    for (offer, error) in cases {
        let first = hello(17, offer);
        let mut child = home
            .command(&test_binaries().facade)
            .args(["machine", "serve"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A valid second frame must not open a daemon after the first is refused.
        writeln!(child.stdin.take().unwrap(), "{first}\n{continuation}").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{first}: {output:?}");
        assert!(output.stderr.is_empty(), "{first}: {}", stderr(&output));
        assert!(output.stdout.ends_with(b"\n"), "{first}: {output:?}");
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            reply,
            json!({ "jsonrpc": "2.0", "id": 17, "error": error }),
            "{first}"
        );
        assert!(
            !home.path.join("framework").exists(),
            "{first}: daemon opened"
        );
    }
}

/// All modes pass an encoded home in one word and keep interactive and saved options distinct.
#[test]
fn ssh_arguments_for_add_connect_and_saved_sessions() {
    const DESTINATION: &str = "qa@peer";
    const REMOTE_HOME: &str = "/two's 家";
    const HOME_HEX: &str = "2f74776f277320e5aeb6";
    let control = Path::new("/tmp/facade-qa-control");

    for mode in [SshMode::Add, SshMode::Connect, SshMode::Saved] {
        let mut expected = [
            "-T",
            "-o",
            "ServerAliveInterval=10",
            "-o",
            "ServerAliveCountMax=3",
        ]
        .map(OsString::from)
        .to_vec();
        if mode == SshMode::Saved {
            expected.extend(["-o", "BatchMode=yes"].map(OsString::from));
        }
        if cfg!(unix) {
            let options: &[&str] = match mode {
                SshMode::Add | SshMode::Saved => &[
                    "-o",
                    "ControlMaster=auto",
                    "-o",
                    "ControlPath=/tmp/facade-qa-control/%C",
                ],
                SshMode::Connect => &["-o", "ControlMaster=no", "-o", "ControlPath=none"],
            };
            expected.extend(options.iter().map(OsString::from));
        }
        expected.extend(
            [
                "--",
                DESTINATION,
                "facade",
                "machine",
                "serve",
                "--home-hex",
                HOME_HEX,
            ]
            .map(OsString::from),
        );
        let words = machine_ssh_args(DESTINATION, Some(REMOTE_HOME), mode, Some(control)).unwrap();
        assert_eq!(words, expected, "{mode:?}");
    }
    assert_eq!(decode_home_hex(HOME_HEX).unwrap(), REMOTE_HOME);
}

#[test]
fn ssh_refuses_a_newer_remote_home_before_serving() {
    let local = TestHome::new("local-older-build");
    let remote = TestHome::new("remote-newer-build");
    let build = format!("999.0.0+framework.1700000000.{}", "d".repeat(40));
    let remote_program = install_script(
        &remote.folder().join("remote-program"),
        "facade",
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$HOME/ssh-program-calls\"\nif [ \"$1\" = --version ]; then printf '%s\\n' 'facade {build}'; exit 0; fi\nexit 64\n"
        ),
    );
    install_machine_ssh_with_programs(&[
        ("newer", &remote, &remote_program),
        ("local", &local, &test_binaries().facade),
    ]);
    let output = run_using(
        &local,
        &test_binaries().facade,
        &[
            "machine",
            "add",
            "--home",
            remote.path.to_str().unwrap(),
            "newer",
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}{}",
        stdout(&output),
        stderr(&output)
    );
    assert!(
        stderr(&output).contains("is newer than local version")
            && stderr(&output).contains("Please update Facade Framework on this machine"),
        "{}",
        stderr(&output)
    );
    assert_eq!(
        std::fs::read_to_string(remote.user_home().join("ssh-program-calls")).unwrap(),
        "--version\n"
    );
    assert!(remote.hello_result().is_none());
}

fn machines_json(home: &TestHome) -> Value {
    connect(home).call_ok("machine.list", json!({}))
}

fn machine_in(listed: &Value, id: &str) -> Option<Value> {
    listed["machines"]
        .as_array()?
        .iter()
        .find(|row| row["machine_id"] == id)
        .cloned()
}

fn machine_json(home: &TestHome, id: &str) -> Option<Value> {
    machine_in(&machines_json(home), id)
}

fn wait_for_machine_state(home: &TestHome, id: &str, state: &str) -> Value {
    let mut found = None;
    assert!(
        wait_until(secs(15), || {
            found = machine_json(home, id).filter(|row| row["state"] == state);
            found.is_some()
        }),
        "could not observe {id} in state {state}: {}; {}",
        machines_json(home),
        home.daemon_log()
    );
    found.unwrap()
}

fn saved_ssh(machine: &Value, initiator: &str, peer: &str) -> Value {
    machine["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|link| {
            link["kind"] == "saved"
                && link["initiator_machine_id"] == initiator
                && link["machine_id"] == peer
        })
        .cloned()
        .unwrap_or_else(|| panic!("no saved SSH link from {initiator} to {peer}: {machine}"))
}

fn name_machine(home: &TestHome, name: &str) -> String {
    let _connection = connect(home);
    let hello = home.hello_result().expect("the local daemon");
    let id = hello["machine_id"]
        .as_str()
        .expect("the local machine")
        .to_string();
    let selector = id.replace('-', "");
    home.run_facade_ok(&["machine", "rename", &selector, name]);
    id
}

fn add_saved(home: &TestHome, destination: &str, other: &TestHome) -> String {
    home.run_facade_ok(&[
        "machine",
        "add",
        "--home",
        other.path.to_str().unwrap(),
        destination,
    ])
}

#[cfg(all(unix, debug_assertions))]
const STAMPED_SSH_BUILD: &str = concat!(env!("CARGO_PKG_VERSION"), "+framework.1700000000.cafe");

#[cfg(all(unix, debug_assertions))]
fn cold_ssh_fixture(build: &str) -> (TestHome, TestHome, std::path::PathBuf) {
    let local = TestHome::new("cold-reader-local");
    let remote = TestHome::new("cold-reader-remote");
    let programs = test_binaries();
    let folder = local.folder().join("cold-reader-build");
    std::fs::create_dir(&folder).unwrap();
    let program = folder.join("facade");
    copy_executable(&programs.facade, &program);
    // machine add runs its own executable as the link helper. Both must read the same ID.
    let stamp = folder.join(format!("facade{}", facade_base::TEST_BUILD_SUFFIX));
    std::fs::write(stamp, format!("{build}\n")).unwrap();
    install_program(&folder, "facade-mcp", &programs.mcp);
    install_machine_ssh(&[("laptop", &local), ("devbox", &remote)], &program);
    run_using_ok(&remote, &program, &["machine", "list"]);
    let hello = remote.hello_result().unwrap();
    assert_eq!(hello["build"], build);
    let id = hello["machine_id"].as_str().unwrap();
    run_using_ok(&remote, &program, &["machine", "rename", id, "devbox"]);
    run_using_ok(&local, &program, &["machine", "add", "devbox"]);
    assert_eq!(local.hello_result().unwrap()["build"], build);
    local.kill_home_processes();
    (local, remote, program)
}

/// NET-53, NET-54. A query learns the default-home reader and a later send can cold dial it.
#[cfg(all(unix, debug_assertions))]
#[test]
fn a_saved_default_home_uses_one_ssh_login_after_daemon_restart() {
    let (local, remote, program) = cold_ssh_fixture(STAMPED_SSH_BUILD);
    // Use the fixture build for local commands too. A newer workspace CLI would replace it.
    let started = run_using_ok(
        &remote,
        &program,
        &["start", "-d", "--name", "worker", "fake"],
    );
    let worker = remote.started_agent(&started);
    let sees_text = |text| {
        wait_until(secs(30), || {
            let screen = run_using(&remote, &program, &["screen", &worker.address]);
            stdout(&screen).contains(text)
        })
    };
    assert!(sees_text("❯"));
    let before = ssh_attempts(&remote);
    let discovery = ssh_discovery(&remote);
    let listed = run_using_ok(&local, &program, &["list", "--machine", "devbox"]);
    assert!(listed.contains("worker"), "{listed}");
    assert_eq!(
        ssh_attempts(&remote),
        format!("{before}batch default cold\n")
    );
    assert_eq!(
        ssh_discovery(&remote),
        format!("{discovery}config\nidentify\n")
    );

    local.kill_home_processes();
    let before = ssh_attempts(&remote);
    let discovery = ssh_discovery(&remote);
    let body = "the first send after restarting the daemon";
    run_using_ok(&local, &program, &["send", "-w", &worker.address, body]);
    assert!(sees_text(body));
    assert_eq!(
        ssh_attempts(&remote),
        format!("{before}batch default cold\n")
    );
    assert_eq!(ssh_discovery(&remote), discovery);
}

/// NET-53. Two different development binaries can report the same build ID.
#[cfg(all(unix, debug_assertions))]
#[test]
fn an_unstamped_build_uses_the_sequential_ssh_bootstrap() {
    let build = concat!(env!("CARGO_PKG_VERSION"), "+framework.dev");
    let (local, remote, program) = cold_ssh_fixture(build);
    let before = ssh_attempts(&remote);
    run_using_ok(&local, &program, &["list", "--machine", "devbox"]);
    assert_eq!(
        ssh_attempts(&remote),
        format!("{before}batch default login\n")
    );
}

/// NET-54. A stale reader gets one ordinary discovery and the choice survives a restart.
#[cfg(all(unix, debug_assertions))]
#[test]
fn a_saved_reader_is_replaced_after_the_login_shell_changes() {
    let (local, remote, program) = cold_ssh_fixture(STAMPED_SSH_BUILD);
    run_using_ok(&local, &program, &["list", "--machine", "devbox"]);
    local.kill_home_processes();

    // NET-54. The remote command exits 255 with a fixed peer diagnostic as its own output.
    // Only OpenSSH evidence can turn this into an interactive login.
    std::fs::write(
        remote.folder().join("ssh-legacy-login-only"),
        "SSH authentication failed.\n",
    )
    .unwrap();
    let before = ssh_attempts(&remote);
    let discovery = ssh_discovery(&remote);
    run_using_ok(&local, &program, &["list", "--machine", "devbox"]);
    assert_eq!(
        ssh_attempts(&remote),
        format!("{before}batch default cold\nbatch default login\n")
    );
    assert_eq!(
        ssh_discovery(&remote),
        format!("{discovery}config\nidentify\n")
    );

    local.kill_home_processes();
    let before = ssh_attempts(&remote);
    let discovery = ssh_discovery(&remote);
    run_using_ok(&local, &program, &["list", "--machine", "devbox"]);
    assert_eq!(
        ssh_attempts(&remote),
        format!("{before}batch default login\n")
    );
    assert_eq!(ssh_discovery(&remote), discovery);
}

/// NET-54. A new route can use the ordinary reader on its first saved dial.
#[cfg(all(unix, debug_assertions))]
#[test]
fn a_first_cold_dial_can_use_the_sequential_login() {
    let (local, remote, program) = cold_ssh_fixture(STAMPED_SSH_BUILD);
    std::fs::write(remote.folder().join("ssh-legacy-login-only"), "").unwrap();

    let before = ssh_attempts(&remote);
    let discovery = ssh_discovery(&remote);
    run_using_ok(&local, &program, &["list", "--machine", "devbox"]);
    assert_eq!(
        ssh_attempts(&remote),
        format!("{before}batch default cold\nbatch default login\n")
    );
    assert_eq!(
        ssh_discovery(&remote),
        format!("{discovery}config\nidentify\n")
    );
}

#[test]
fn an_authenticated_batch_readd_updates_the_same_saved_machine() {
    let local = TestHome::new("readd-local");
    let remote = TestHome::new("readd-remote");
    install_machine_ssh(
        &[("laptop", &local), ("devbox", &remote)],
        &test_binaries().facade,
    );
    let local_id = name_machine(&local, "laptop");
    let remote_id = name_machine(&remote, "devbox");
    add_saved(&local, "devbox", &remote);
    let attempts = ssh_attempts(&remote);
    let serves = ssh_serves(&remote);

    let remote_home = remote.path.to_str().unwrap();
    local.run_facade_ok(&[
        "machine",
        "add",
        "--home",
        remote_home,
        "-p",
        "2222",
        "devbox",
    ]);
    let machine = machine_json(&local, &local_id).expect("the local roster row");
    let saved = saved_ssh(&machine, &local_id, &remote_id);
    assert_eq!(
        saved["transport"]["ssh_args"],
        json!(["-p", "2222", "devbox"])
    );
    assert_eq!(saved["transport"]["remote_home"], remote_home);
    let after = ssh_attempts(&remote);
    let new_attempts = after.strip_prefix(&attempts).unwrap();
    assert!(new_attempts.contains("batch 2222 "), "{after}");
    assert!(
        new_attempts.lines().all(|line| line.starts_with("batch ")),
        "{after}"
    );
    assert!(
        !ssh_serves(&remote)
            .strip_prefix(&serves)
            .unwrap()
            .contains("admin")
    );
}

#[test]
fn a_guarded_removal_matches_the_exact_saved_id_even_when_a_name_matches() {
    let local = TestHome::new("guarded-remove-local");
    let remote = TestHome::new("guarded-remove-remote");
    install_machine_ssh(
        &[("laptop", &local), ("devbox", &remote)],
        &test_binaries().facade,
    );
    let local_id = name_machine(&local, "laptop");
    // The name is a valid full machine ID, but it belongs to no machine in this pair.
    let absent_id = "6cac4a9c-6bf1-4513-96f5-d5b2bb9aa13d";
    let remote_id = name_machine(&remote, absent_id);
    assert_ne!(remote_id, absent_id);
    add_saved(&local, "devbox", &remote);
    let attempts = ssh_attempts(&remote);

    let mut daemon = connect(&local);
    let absent = daemon.call(
        "machine.remove",
        json!({ "machine": absent_id, "expected_machine_id": absent_id }),
    );
    assert_eq!(error_reason(&absent), "not_found", "{absent}");
    let saved = machine_json(&local, &local_id).expect("the local roster row");
    assert_eq!(saved_ssh(&saved, &local_id, &remote_id)["kind"], "saved");

    let removed = daemon.call_ok(
        "machine.remove",
        json!({ "machine": remote_id, "expected_machine_id": remote_id }),
    );
    assert_eq!(removed["machine_id"], remote_id);
    assert_eq!(ssh_attempts(&remote), attempts);
}

/// Both removal entry points select a saved route by ID while another peer has the same name.
#[test]
fn daemon_and_shell_remove_only_the_selected_saved_route() {
    let local = TestHome::new("exact-remove-local");
    let selected = TestHome::new("exact-remove-selected");
    let decoy = TestHome::new("exact-remove-decoy");
    install_machine_ssh(
        &[
            ("laptop", &local),
            ("selected", &selected),
            ("decoy", &decoy),
        ],
        &test_binaries().facade,
    );
    let local_id = name_machine(&local, "laptop");
    let selected_id = name_machine(&selected, "devbox");
    let decoy_id = name_machine(&decoy, "devbox");
    assert_ne!(selected_id, decoy_id);
    let kept = decoy.start_fake("kept");
    add_saved(&local, "decoy", &decoy);
    wait_for_route(&local, &decoy_id, &[&decoy_id]);

    let save_selected = || {
        add_saved(&local, "selected", &selected);
        wait_for_route(&local, &selected_id, &[&selected_id]);
        let listed = machines_json(&local);
        for id in [&selected_id, &decoy_id] {
            let peer = machine_in(&listed, id).expect("both saved peers are listed");
            assert_eq!(peer["name"], "devbox", "{peer}");
        }
        machine_in(&listed, &local_id).expect("the route owner's roster row")
    };
    let both = save_selected();
    let selected_route = saved_ssh(&both, &local_id, &selected_id);
    let decoy_route = saved_ssh(&both, &local_id, &decoy_id);
    let attempts = || (ssh_attempts(&selected), ssh_attempts(&decoy));
    let retained_route = || {
        let listed = machines_json(&local);
        let owner = machine_in(&listed, &local_id).expect("the route owner's roster row");
        assert!(
            !owner["connections"].as_array().unwrap().iter().any(|link| {
                link["kind"] == "saved"
                    && link["initiator_machine_id"] == local_id
                    && link["machine_id"] == selected_id
            }),
            "the selected route is still saved: {listed}"
        );
        assert!(
            machine_in(&listed, &selected_id).is_none_or(|peer| peer.get("route").is_none()),
            "the selected peer still has a route: {listed}"
        );
        let survivor = machine_in(&listed, &decoy_id).expect("the same-named peer stays listed");
        assert_eq!(survivor["name"], "devbox", "{survivor}");
        saved_ssh(&owner, &local_id, &decoy_id)
    };

    let before = attempts();
    let removed = connect(&local).call_ok(
        "machine.remove",
        json!({ "machine": "devbox", "expected_machine_id": selected_id }),
    );
    assert_eq!(
        removed,
        json!({ "machine_id": selected_id, "name": "devbox", "reachable": false,
            "transport": selected_route["transport"] }),
    );
    assert_eq!(retained_route(), decoy_route);
    assert_eq!(attempts(), before);

    let restored = save_selected();
    assert_eq!(
        saved_ssh(&restored, &local_id, &selected_id),
        selected_route
    );
    let before = attempts();
    let shell = local.run_facade(&["machine", "remove", &selected_id]);
    assert_eq!(shell.status.code(), Some(0), "{}", stderr(&shell));
    assert_eq!(
        stdout(&shell),
        "No Facade Framework SSH key from this machine was found on devbox.\n\
         Removed the saved connection to devbox.\n"
    );
    assert_eq!(retained_route(), decoy_route);
    // The Shell logs in to the selected machine alone to take its key back (SEC-36).
    assert_ne!(ssh_attempts(&selected), before.0);
    assert_eq!(ssh_attempts(&decoy), before.1);
    let before = attempts();

    // A cold read checks what was saved, then an exact agent query uses the surviving route.
    local.kill_home_processes();
    assert_eq!(retained_route()["transport"], decoy_route["transport"]);
    assert_eq!(attempts(), before);
    let reference = json!({ "machine_id": decoy_id, "agent_id": kept.id });
    let inspected = connect(&local).call_ok("agent.inspect", json!({ "target": reference }));
    assert_eq!(inspected["agent"]["reference"], reference, "{inspected}");
    assert_eq!(inspected["agent"]["pid"], kept.pid, "{inspected}");
    assert_eq!(process_identity(kept.pid), kept.process);
    assert_eq!(ssh_attempts(&selected), before.0);
    assert_ne!(ssh_attempts(&decoy), before.1);
    println!(
        "Daemon and Shell removed {selected_id}. The cold saved route to the other devbox {decoy_id} reached {reference} with PID {}.",
        kept.pid
    );
}

/// A saved destination must introduce its original machine before it can serve any agent.
#[test]
fn a_saved_destination_refuses_a_different_peer_and_keeps_exact_agent_refs() {
    let local = TestHome::new("wrong-peer-origin");
    let peer = TestHome::new("wrong-peer-expected");
    let other = TestHome::new("wrong-peer-unexpected");
    let facade = &test_binaries().facade;
    install_machine_ssh(
        &[("origin", &local), ("devbox", &peer), ("other", &other)],
        facade,
    );
    let local_id = name_machine(&local, "origin");
    let peer_id = name_machine(&peer, "devbox");
    let other_id = name_machine(&other, "other");
    assert_ne!(peer_id, other_id);
    let local_run = local.start_fake_with("worker", &[("FAKECLI_NAME", "local marker")]);
    let peer_run = peer.start_fake_with("worker", &[("FAKECLI_NAME", "peer marker")]);
    assert_eq!(local_run.id, peer_run.id);
    assert!(add_saved(&local, "devbox", &peer).contains("Saved the connection to devbox."));
    wait_for_route(&local, &peer_id, &[&peer_id]);
    let saved = || {
        saved_ssh(
            &machine_json(&local, &local_id).unwrap(),
            &local_id,
            &peer_id,
        )
    };
    let before = saved();
    assert_eq!(before["transport"]["ssh_destination"], "devbox");
    assert_eq!(before["state"], "connected");

    // Relay a new connection for the saved destination to the other real daemon.
    let other_run = other.start_fake("other worker");
    let connections_before = machine_json(&local, &local_id).unwrap()["connections"].clone();
    let mut opening = ManualReadClient::open(&local);
    opening.send(
        1,
        "call",
        json!({ "op": "machine.connect", "args": { "kind": "saved", "transport": before["transport"] } }),
    );
    let authorized = opening
        .read_message()
        .expect("machine connection authorization");
    assert_eq!(authorized["id"], 1, "{authorized}");
    assert_eq!(
        authorized["result"]["expected_machine_id"], peer_id,
        "{authorized}"
    );
    let hello = opening
        .read_message()
        .expect("the origin daemon's machine hello");
    assert_eq!(hello["method"], "hello", "{hello}");
    assert_eq!(
        hello["params"]["machine"]["machine_id"], local_id,
        "{hello}"
    );
    let mut remote = other
        .command(facade)
        .args(["machine", "serve", "--no-start"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(remote.stdin.take().unwrap(), "{hello}").unwrap();
    let served = remote.wait_with_output().unwrap();
    let output = stdout(&served);
    let reply: Value = serde_json::from_str(
        output
            .lines()
            .next()
            .expect("the other daemon's hello reply"),
    )
    .unwrap();
    assert_eq!(reply["id"], hello["id"], "{reply}");
    assert_eq!(reply["result"]["api_version"], 1, "{reply}");
    assert_eq!(reply["result"]["machine_id"], other_id, "{reply}");
    writeln!(opening.writer, "{reply}").unwrap();
    let refused = opening.read_message().expect("the mismatch notification");
    assert_eq!(refused["method"], "connect_failed", "{refused}");
    assert_eq!(refused["jsonrpc"], "2.0", "{refused}");
    assert!(refused.get("id").is_none(), "{refused}");
    let after = opening
        .read_frame()
        .expect("the refused handoff ends cleanly");
    assert!(after.is_none(), "unexpected frame after refusal: {after:?}");
    let error = &refused["params"]["error"]["data"];
    assert_eq!(error["reason"], "machine_id_mismatch", "{refused}");
    assert_eq!(
        error["details"]["expected_machine_id"], peer_id,
        "{refused}"
    );
    assert_eq!(error["details"]["machine_id"], other_id, "{refused}");
    assert!(alive(&other_run.process));
    assert!(machine_json(&local, &other_id).is_none());
    assert_eq!(
        machine_json(&local, &local_id).unwrap()["connections"],
        connections_before,
        "the failed handoff records no successful connection",
    );
    assert_eq!(saved(), before);
    wait_for_route(&local, &peer_id, &[&peer_id]);

    let mut wire = connect(&local);
    let ambiguous = wire.call("agent.inspect", json!({ "target": "worker" }));
    assert_eq!(
        error_reason(&ambiguous),
        "ambiguous_reference",
        "{ambiguous}"
    );
    let candidates = ambiguous["error"]["data"]["details"]["candidates"]
        .as_array()
        .unwrap();
    assert_eq!(candidates.len(), 2, "{ambiguous}");
    for (machine, worker, marker) in [
        (&local_id, &local_run, "local marker"),
        (&peer_id, &peer_run, "peer marker"),
    ] {
        assert!(candidates.contains(&json!(worker.address)), "{ambiguous}");
        let reference = json!({ "machine_id": machine, "agent_id": worker.id });
        let found = wire.call_ok("agent.inspect", json!({ "target": reference }));
        assert_eq!(found["agent"]["reference"], reference, "{found}");
        assert_eq!(found["agent"]["pid"], worker.pid, "{found}");
        assert_eq!(process_identity(worker.pid), worker.process);
        let screen = wire.call_ok("agent.screen", json!({ "target": reference }));
        assert!(
            screen["text"].as_str().unwrap().contains(marker),
            "{screen}"
        );
    }
}

#[test]
fn cold_roster_and_local_lists_never_use_a_saved_ssh_route() {
    let local = TestHome::new("cold-local");
    let remote = TestHome::new("cold-remote");
    install_machine_ssh(
        &[("laptop", &local), ("devbox", &remote)],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    name_machine(&remote, "devbox");
    remote.start_fake("RemoteWorker");
    let session = "86da4482-2bae-4a45-b193-a5664c19826a";
    let saved = local.start_fake_with("Ada", &[("FAKECLI_SESSION", session)]);
    assert!(wait_until(LOADED_TIMEOUT, || local
        .inspect_agent(&saved.address)["agent"]["session"]
        == session));
    local.run_facade_ok(&["stop", &saved.address]);
    add_saved(&local, "devbox", &remote);
    let attempts = ssh_attempts(&remote);
    assert!(!attempts.is_empty());

    // Each command starts with its own cold daemon and the same committed saved route.
    local.kill_home_processes();
    assert!(local.hello_result().is_none());
    let roster = local.run_facade(&["machine", "list"]);
    assert_eq!(
        (roster.status.code(), stderr(&roster)),
        (Some(0), String::new())
    );
    let roster = Table::parse(&stdout(&roster));
    let saved_machine = roster.row("Name", "devbox").expect("the saved machine");
    assert_eq!(roster.cell(saved_machine, "State"), "Disconnected");
    assert_eq!(roster.cell(saved_machine, "Route"), "Direct");
    assert_eq!(roster.cell(saved_machine, "Saved"), "Yes");
    assert_eq!(ssh_attempts(&remote), attempts);

    local.kill_home_processes();
    assert!(local.hello_result().is_none());
    let listed = local.run_facade(&["list", "--local"]);
    assert_eq!(listed.status.code(), Some(0), "{}", stderr(&listed));
    assert!(listed.stdout.is_empty());
    assert_eq!(
        stderr(&listed),
        "No running agents or connected guests on laptop.\n  Tip: Run 'facade start codex' to start an agent, or 'facade resume' to find resumable agents and saved sessions.\n"
    );
    assert_eq!(ssh_attempts(&remote), attempts);

    local.kill_home_processes();
    assert!(local.hello_result().is_none());
    let resumed = local.run_facade(&["resume", "--local"]);
    assert_eq!(resumed.status.code(), Some(0), "{}", stderr(&resumed));
    assert_eq!(
        stderr(&resumed),
        "  Tip: Run 'facade resume <REFERENCE>' to resume an agent or saved session.\n"
    );
    let table = Table::parse(&stdout(&resumed));
    assert_eq!(table.column("Reference"), [saved.address.as_str()]);
    assert_eq!(table.column("Type"), ["Managed"]);
    assert_eq!(ssh_attempts(&remote), attempts);

    local.kill_home_processes();
    assert!(local.hello_result().is_none());
    let stopped = local.run_facade(&["stop", "--local"]);
    assert_eq!(stopped.status.code(), Some(0), "{}", stderr(&stopped));
    assert!(stopped.stdout.is_empty());
    assert_eq!(
        stderr(&stopped),
        "No running managed agents to stop on laptop.\n"
    );
    assert_eq!(ssh_attempts(&remote), attempts);
}

#[test]
fn reachable_list_and_stop_query_awake_peers_without_waking_sleeping_ones() {
    let local = TestHome::new("scope-local");
    let awake = TestHome::new("scope-awake");
    let sleeping = TestHome::new("scope-sleeping");
    let unavailable = TestHome::new("scope-login");
    install_machine_ssh(
        &[
            ("laptop", &local),
            ("devbox", &awake),
            ("staging", &sleeping),
            ("gpu", &unavailable),
        ],
        &test_binaries().facade,
    );
    let local_id = name_machine(&local, "laptop");
    let awake_id = name_machine(&awake, "devbox");
    name_machine(&sleeping, "staging");
    name_machine(&unavailable, "gpu");
    for (destination, peer) in [
        ("devbox", &awake),
        ("staging", &sleeping),
        ("gpu", &unavailable),
    ] {
        add_saved(&local, destination, peer);
    }
    local.kill_home_processes();
    sleeping.kill_home_processes();
    unavailable.kill_home_processes();
    std::fs::write(unavailable.folder().join("ssh-needs-login"), []).unwrap();
    assert!(sleeping.hello_result().is_none() && unavailable.hello_result().is_none());
    let session = "3182c480-42a0-4aa0-b112-58e2c865031c";
    let worker = awake.start_fake_with(
        "Worker",
        &[("FAKECLI_SESSION", session), ("FAKECLI_STATUS", "1")],
    );
    assert!(wait_until(LOADED_TIMEOUT, || awake
        .inspect_agent(&worker.address)["agent"]["session"]
        == session));
    let local_session = "77bc3b1c-ba9c-41c3-9043-1a5c63e71b77";
    let pixel = local.start_fake_with("Pixel", &[("FAKECLI_SESSION", local_session)]);
    assert!(wait_until(LOADED_TIMEOUT, || local
        .inspect_agent(&pixel.address)["agent"]["session"]
        == local_session));

    let previous = ssh_serves(&sleeping);
    let named = local.run_facade(&["stop", "--machine", "staging"]);
    assert_eq!(named.status.code(), Some(0), "{}", stderr(&named));
    assert!(named.stdout.is_empty());
    assert_eq!(
        stderr(&named),
        "No running managed agents to stop on staging.\n"
    );
    assert_eq!(ssh_serves(&sleeping), format!("{previous}no-start\n"));
    assert!(sleeping.hello_result().is_none());
    assert!(alive(&worker.process) && alive(&pixel.process));

    let previous = ssh_serves(&sleeping);
    let listed = local.run_facade(&["list"]);
    assert_eq!(listed.status.code(), Some(0), "{}", stderr(&listed));
    let table = Table::parse(&stdout(&listed));
    assert_eq!(table.column("Reference"), [&pixel.address, &worker.address]);
    let warning = stderr(&listed);
    assert!(
        warning.starts_with("Warning: ") && warning.contains("gpu"),
        "{warning}"
    );
    assert!(
        warning.ends_with("  Tip: Run 'facade machine list' to check the connection status.\n"),
        "{warning}"
    );
    assert_eq!(ssh_serves(&sleeping), format!("{previous}no-start\n"));
    assert!(sleeping.hello_result().is_none());

    assert!(wait_until(LOADED_TIMEOUT, || awake
        .inspect_agent(&worker.address)["agent"]["state"]
        == "idle"));
    let remote_only = local.run_facade(&["list", "--machine", "devbox"]);
    assert_eq!(
        (remote_only.status.code(), stderr(&remote_only)),
        (Some(0), String::new())
    );
    let remote_only = Table::parse(&stdout(&remote_only));
    assert_eq!(remote_only.column("Reference"), [worker.address.as_str()]);
    assert_eq!(remote_only.column("Name"), ["Worker"]);
    assert_eq!(remote_only.column("State"), ["Idle"]);
    assert!(alive(&worker.process) && alive(&pixel.process));

    let previous = ssh_serves(&sleeping);
    let stopped = local.run_facade(&["stop", "--all"]);
    assert_eq!(stopped.status.code(), Some(1), "{}", stderr(&stopped));
    assert_eq!(
        stdout(&stopped),
        format!(
            "Stopping Pixel ({}).\nStopping Worker ({}).\n",
            pixel.address, worker.address
        )
    );
    let stopped_error = stderr(&stopped);
    assert!(
        stopped_error.starts_with("Error: Could not connect to machine \"gpu\": ")
            && stopped_error
                .contains("Could not connect to gpu at gpu: SSH authentication failed.")
            && stopped_error
                .ends_with("  Tip: Run 'facade machine list' to check the connection status.\n"),
        "{stopped_error}"
    );
    assert_eq!(ssh_serves(&sleeping), format!("{previous}no-start\n"));
    assert!(wait_until(LOADED_TIMEOUT, || !alive(&worker.process)
        && !alive(&pixel.process)));
    assert!(sleeping.hello_result().is_none() && unavailable.hello_result().is_none());

    let previous = ssh_serves(&sleeping);
    let named = local.run_facade(&["list", "--machine", "staging"]);
    assert_eq!(named.status.code(), Some(0), "{}", stderr(&named));
    assert!(named.stdout.is_empty());
    assert_eq!(
        stderr(&named),
        "No running agents or connected guests on staging.\n  Tip: Run 'facade start --machine staging codex' to start an agent, or 'facade resume --machine staging' to find resumable agents and saved sessions.\n"
    );
    assert_eq!(ssh_serves(&sleeping), format!("{previous}wake\n"));
    assert!(sleeping.hello_result().is_some());

    // A person's resume list wakes each machine it can reach and lists what can resume there.
    let previous = ssh_serves(&awake);
    local.kill_home_processes();
    awake.kill_home_processes();
    assert!(local.hello_result().is_none() && awake.hello_result().is_none());
    let reachable = local.run_facade(&["resume"]);
    assert_eq!(reachable.status.code(), Some(0), "{}", stderr(&reachable));
    let table = Table::parse(&stdout(&reachable));
    assert!(table.column("Reference").contains(&worker.address.as_str()));
    assert_eq!(ssh_serves(&awake), format!("{previous}wake\n"));
    assert!(awake.hello_result().is_some());

    let resumable = local.run_facade(&["resume", "--machine", "devbox"]);
    assert_eq!(resumable.status.code(), Some(0), "{}", stderr(&resumable));
    assert_eq!(
        stderr(&resumable),
        "  Tip: Run 'facade resume <REFERENCE>' to resume an agent or saved session.\n"
    );
    let table = Table::parse(&stdout(&resumable));
    assert_eq!(table.column("Type"), ["Managed"]);
    assert_eq!(table.column("Reference"), [worker.address.as_str()]);
    // Query each eligible stopped run from the same caller, changing only the machine.
    let folder = real_path(&awake.project).unwrap();
    let mut client = connect(&local);
    for (selector, holder, machine_id, run, name, session) in [
        ("laptop", &local, &local_id, &pixel, "Pixel", local_session),
        ("devbox", &awake, &awake_id, &worker, "Worker", session),
    ] {
        let stopped = holder.inspect_agent(&run.address)["agent"].clone();
        let reference = &stopped["reference"];
        let expected_folder = real_path(&holder.project).unwrap();
        assert_eq!(stopped["process"], "ended", "{stopped}");
        assert_eq!(reference["machine_id"], *machine_id, "{stopped}");
        assert_eq!(stopped["session"], session, "{stopped}");
        assert_eq!(stopped["cwd"], json!(expected_folder), "{stopped}");
        let listed = client.call_ok(
            "agent.resume_list",
            json!({
                "scope": { "kind": "machine", "machine": selector },
                "folder": folder, "folder_scope": "all",
            }),
        );
        let [machine] = listed["machines"].as_array().unwrap().as_slice() else {
            panic!("expected only {selector} to answer: {listed}");
        };
        assert_eq!(machine["machine_id"], *machine_id, "{listed}");
        assert_eq!(machine["name"], selector, "{listed}");
        assert_eq!(machine["status"], "answered", "{listed}");
        let [item] = listed["items"].as_array().unwrap().as_slice() else {
            panic!("expected only {name} to be resumable on {selector}: {listed}");
        };
        assert_eq!(
            item["target"],
            json!({ "kind": "agent", "reference": reference }),
            "{listed}"
        );
        assert_eq!(item["agent"], *reference, "{listed}");
        assert_eq!(item["machine_id"], *machine_id, "{listed}");
        assert_eq!(item["cli"], "fake", "{listed}");
        assert_eq!(item["folder"], json!(expected_folder), "{listed}");
        assert_eq!(item["session"], session, "{listed}");
        assert_eq!(item["name"], name, "{listed}");
        assert_eq!(item["stopped"], true, "{listed}");
        println!("agent.resume_list selected {selector} {machine_id}: {item}");
    }

    let resumed = local.run_facade(&["resume", "-d", table.column("Reference")[0]]);
    assert_eq!(resumed.status.code(), Some(0), "{}", stderr(&resumed));
    assert!(resumed.stderr.is_empty(), "{}", stderr(&resumed));
    assert_eq!(
        stdout(&resumed),
        format!("Resumed Worker ({}) in the background.\n", worker.address)
    );
    assert_ne!(
        awake.started_agent(&stdout(&resumed)).process,
        worker.process
    );
}

/// A one-way add warns what the connection allows and how the other machine can reach this one.
/// A relative remote home is refused before SSH runs.
#[test]
fn a_one_way_add_says_how_to_keep_a_connection_open() {
    let local = TestHome::new("oneway-laptop");
    let remote = TestHome::new("oneway-devbox");
    install_machine_ssh(
        &[("laptop", &local), ("devbox", &remote)],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    name_machine(&remote, "devbox");

    let relative = local.run_facade(&["machine", "add", "--home", "~/.facade-x", "devbox"]);
    let refused = stderr(&relative);
    assert_ne!(relative.status.code(), Some(0), "{refused}");
    assert!(refused.contains("expected an absolute path"), "{refused}");
    assert!(!refused.contains("over SSH"), "{refused}");
    assert!(!remote.folder().join("ssh-attempts").exists());

    let home = remote.path.to_str().unwrap();
    let added = local.run_facade(&["machine", "add", "--home", home, "devbox"]);
    let notes = stderr(&added);
    assert_eq!(added.status.code(), Some(0), "{notes}");
    assert!(
        notes.contains(
            "Note: While connected, devbox and any machine with a route from it can control agents \
             on this machine and start new ones, even with YOLO off. Only connect to machines you \
             trust.\n"
        ),
        "{notes}"
    );
    assert!(
        notes.contains(&format!(
            "Note: devbox has no saved connection back to this machine. Its agents can reach agents \
             here only while a connection is open.\n  Tip: To keep a connection open, run: facade \
             machine connect --home {home} devbox\n"
        )),
        "{notes}"
    );
}

/// A machine whose SSH never answers cannot hold list_agents past its time: the machines that
/// answered are listed, and the silent one says why.
#[cfg(unix)]
#[test]
fn list_agents_answers_in_time_when_a_machine_never_answers() {
    let local = TestHome::new("partial-local");
    let awake = TestHome::new("partial-awake");
    let silent = TestHome::new("partial-silent");
    install_machine_ssh(
        &[("laptop", &local), ("devbox", &awake), ("gpu", &silent)],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    name_machine(&awake, "devbox");
    let silent_id = name_machine(&silent, "gpu");
    add_saved(&local, "devbox", &awake);
    add_saved(&local, "gpu", &silent);
    std::fs::write(silent.folder().join("ssh-hold"), []).unwrap();
    silent.kill_home_processes();
    assert!(
        wait_until(secs(15), || machine_json(&local, &silent_id)
            .is_some_and(|row| row["state"] != "online")),
        "gpu still looks connected"
    );

    let mut guest = McpTestClient::spawn(&local, local.command(&test_binaries().mcp));
    let asked = Instant::now();
    let listed = guest.call("list_agents", json!({}));
    let took = asked.elapsed();
    std::fs::remove_file(silent.folder().join("ssh-hold")).unwrap();
    assert_eq!(listed["status"], "success", "{listed}");
    assert!(took < secs(10), "list_agents took {took:?}");
    let machines = listed["data"]["machines"].as_array().unwrap();
    let row = |name: &str| {
        machines
            .iter()
            .find(|machine| machine["name"] == name)
            .unwrap_or_else(|| panic!("no {name} row: {listed}"))
    };
    assert_eq!(row("devbox")["status"], "answered", "{listed}");
    assert!(row("devbox")["clis"].is_array(), "{listed}");
    assert_eq!(row("gpu")["status"], "timed_out", "{listed}");
    assert_eq!(
        row("gpu")["error"],
        "The machine did not respond before the request deadline",
        "{listed}"
    );
}

/// `facade status` starts this machine's daemon and wakes each saved machine with the Facade
/// Framework it has: an older build serves as it is, and a machine without one or needing a login
/// is named with the reason.
#[cfg(unix)]
#[test]
fn status_wakes_saved_machines_without_installing() {
    let local = TestHome::new("status-wake-local");
    let older = TestHome::new("status-wake-older");
    let missing = TestHome::new("status-wake-missing");
    let login = TestHome::new("status-wake-login");
    install_machine_ssh(
        &[
            ("laptop", &local),
            ("devbox", &older),
            ("staging", &missing),
            ("gpu", &login),
        ],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    for (destination, peer) in [("devbox", &older), ("staging", &missing), ("gpu", &login)] {
        name_machine(peer, destination);
        add_saved(&local, destination, peer);
    }
    for home in [&local, &older, &missing, &login] {
        home.kill_home_processes();
    }
    // The older machine reports an earlier build and then serves with the tested one.
    let older_build = format!("0.0.0+framework.1700000000.{}", "d".repeat(40));
    let older_program = older.path.join("framework/bin/facade");
    let older_script = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '%s\\n' 'facade {older_build}'; exit 0; fi\nexec '{}' \"$@\"\n",
        test_binaries().facade.display()
    );
    // The fixture links the home's program to the tested build; replace the link, not its target.
    std::fs::remove_file(&older_program).unwrap();
    install_script(older_program.parent().unwrap(), "facade", &older_script);
    std::fs::remove_file(missing.path.join("framework/bin/facade")).unwrap();
    std::fs::remove_file(missing.user_home().join(".local/bin/facade")).unwrap();
    std::fs::write(login.folder().join("ssh-needs-login"), []).unwrap();
    assert!(local.hello_result().is_none() && older.hello_result().is_none());

    let status = local.run_facade(&["status"]);
    let out = stdout(&status);
    assert_eq!(
        (status.status.code(), stderr(&status).as_str()),
        (Some(0), ""),
        "{out}"
    );
    assert!(out.starts_with("Facade Framework "), "{out}");
    assert!(local.hello_result().is_some(), "status started no daemon");
    assert!(older.hello_result().is_some(), "status did not wake devbox");
    assert!(
        ssh_serves(&older).ends_with("wake\n"),
        "{}",
        ssh_serves(&older)
    );
    assert_eq!(
        std::fs::read_to_string(&older_program).unwrap(),
        older_script,
        "status updated devbox"
    );
    let clis = out
        .split_once("\nAvailable CLIs\n")
        .expect("status lists CLIs")
        .1;
    let row = |name: &str| {
        clis.lines()
            .find(|line| line.split_whitespace().next() == Some(name))
            .unwrap_or_else(|| panic!("no {name} row: {out}"))
            .to_owned()
    };
    assert!(!row("devbox").contains("Could not list CLIs"), "{out}");
    assert!(
        row("staging").contains("Could not list CLIs: Facade Framework is not installed"),
        "{out}"
    );
    assert!(row("gpu").contains("Could not list CLIs: "), "{out}");
    assert!(missing.hello_result().is_none() && login.hello_result().is_none());

    // A start without a CLI lists CLIs as a query: it says why staging cannot list them and
    // installs nothing there.
    let listing = local.run_facade(&["start", "--machine", "staging"]);
    let refused = stderr(&listing);
    // Missing a CLI stays a usage error.
    assert_eq!(listing.status.code(), Some(2), "{refused}");
    assert!(
        refused.starts_with(
            "Error: Could not list the CLIs on \"staging\": Facade Framework is not installed on "
        ) && refused.contains(INSTALLS_IT)
            && refused.contains(
                "  Tip: Specify a CLI to start, for example 'facade start --machine staging codex'."
            ),
        "{refused}"
    );
    assert!(missing.hello_result().is_none());

    // A model's list_agents wakes the machine again to list what it can start.
    older.kill_home_processes();
    assert!(older.hello_result().is_none());
    let mut guest = McpTestClient::spawn(&local, local.command(&test_binaries().mcp));
    let listed = guest.call("list_agents", json!({}));
    assert_eq!(listed["status"], "success", "{listed}");
    assert!(
        older.hello_result().is_some(),
        "list_agents did not wake devbox"
    );
    let devbox = listed["data"]["machines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|machine| machine["name"] == "devbox")
        .unwrap_or_else(|| panic!("no devbox row: {listed}"))
        .clone();
    assert!(devbox["clis"].is_array(), "{listed}");
    assert_eq!(
        std::fs::read_to_string(&older_program).unwrap(),
        older_script,
        "list_agents updated devbox"
    );
}

/// What a refusal says installs Facade Framework on a machine that has none.
#[cfg(unix)]
const INSTALLS_IT: &str = "Start an agent there over a direct connection, or use the CLI command \
                           'facade machine add' to install it.";

/// A query that names a machine wakes it with the Facade Framework it has and installs nothing:
/// `list --machine` and `resume --machine` list an older build as it is, and for a machine
/// without Facade Framework say that nothing was installed and what installs it. A start there,
/// over the direct connection, still installs.
#[cfg(unix)]
#[test]
fn a_query_that_names_a_machine_installs_nothing() {
    let local = TestHome::new("named-query-local");
    let older = TestHome::new("named-query-older");
    let missing = TestHome::new("named-query-missing");
    install_machine_ssh(
        &[
            ("laptop", &local),
            ("devbox", &older),
            ("staging", &missing),
        ],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    let older_id = name_machine(&older, "devbox");
    add_saved(&local, "devbox", &older);
    name_machine(&missing, "staging");
    add_saved(&local, "staging", &missing);
    for home in [&local, &older, &missing] {
        home.kill_home_processes();
    }
    // The older machine reports an earlier build and then serves with the tested one.
    let older_build = format!("0.0.0+framework.1700000000.{}", "d".repeat(40));
    let older_program = older.path.join("framework/bin/facade");
    let older_script = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '%s\\n' 'facade {older_build}'; exit 0; fi\nexec '{}' \"$@\"\n",
        test_binaries().facade.display()
    );
    std::fs::remove_file(&older_program).unwrap();
    install_script(older_program.parent().unwrap(), "facade", &older_script);
    let missing_program = missing.path.join("framework/bin/facade");
    std::fs::remove_file(&missing_program).unwrap();
    std::fs::remove_file(missing.user_home().join(".local/bin/facade")).unwrap();

    for command in [
        ["list", "--machine", "devbox"],
        ["resume", "--machine", "devbox"],
    ] {
        older.kill_home_processes();
        assert!(older.hello_result().is_none());
        // The next query must open a new session, which checks the build devbox has.
        assert!(
            wait_until(secs(30), || machine_json(&local, &older_id)
                .is_none_or(|row| row.get("route").is_none())),
            "{}",
            local.daemon_log()
        );
        let listed = local.run_facade(&command);
        assert_eq!(
            listed.status.code(),
            Some(0),
            "{command:?}: {}{}",
            stdout(&listed),
            stderr(&listed)
        );
        assert!(
            older.hello_result().is_some(),
            "{command:?} did not wake devbox"
        );
        assert!(
            ssh_serves(&older).ends_with("wake\n"),
            "{}",
            ssh_serves(&older)
        );
        assert_eq!(
            std::fs::read_to_string(&older_program).unwrap(),
            older_script,
            "{command:?} updated devbox"
        );
    }

    for command in [
        ["list", "--machine", "staging"],
        ["resume", "--machine", "staging"],
    ] {
        let refused = local.run_facade(&command);
        let said = stderr(&refused);
        assert_eq!(refused.status.code(), Some(1), "{command:?}: {said}");
        assert!(
            said.starts_with("Error: Facade Framework is not installed on ")
                && said.ends_with(&format!("; nothing was installed. {INSTALLS_IT}\n")),
            "{command:?}: {said}"
        );
        assert!(missing.hello_result().is_none());
        assert!(
            !missing_program.exists(),
            "{command:?} installed on staging"
        );
    }

    // A start installs on the machine without Facade Framework and upgrades the older one; the
    // fixture has no download for either.
    for machine in ["staging", "devbox"] {
        older.kill_home_processes();
        let start = local.run_facade(&["start", "-d", "--machine", machine, "fake"]);
        let said = stderr(&start);
        assert_eq!(start.status.code(), Some(1), "{machine}: {said}");
        assert!(
            said.contains("Could not download Facade Framework installer.")
                && said.contains(&format!(" manually on {machine}, run:")),
            "{machine}: {said}"
        );
    }
}

/// Operations on an agent already running on an older machine wake it with the build it has: a
/// send and an Attach work, and nothing upgrades it.
#[cfg(unix)]
#[test]
fn operations_on_an_older_machine_s_agent_do_not_upgrade_it() {
    let local = TestHome::new("older-ops-local");
    let older = TestHome::new("older-ops-devbox");
    install_machine_ssh(
        &[("laptop", &local), ("devbox", &older)],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    name_machine(&older, "devbox");
    let worker = older.start_fake("worker");
    add_saved(&local, "devbox", &older);
    // From now on devbox reports an earlier build and then serves with the tested one.
    let older_build = format!("0.0.0+framework.1700000000.{}", "d".repeat(40));
    let older_program = older.path.join("framework/bin/facade");
    let older_script = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '%s\\n' 'facade {older_build}'; exit 0; fi\nexec '{}' \"$@\"\n",
        test_binaries().facade.display()
    );
    std::fs::remove_file(&older_program).unwrap();
    install_script(older_program.parent().unwrap(), "facade", &older_script);

    // Each operation opens a new session, which checks the build devbox has.
    local.kill_home_processes();
    local.run_facade_ok(&["send", &worker.address, "from laptop"]);
    assert_eq!(
        std::fs::read_to_string(&older_program).unwrap(),
        older_script,
        "the send upgraded devbox"
    );

    local.kill_home_processes();
    let mut viewer = TestTerminal::spawn(
        local
            .command(&test_binaries().facade)
            .args(["attach", &worker.address]),
        100,
        30,
    );
    assert!(
        viewer.wait_for(LOADED_TIMEOUT, |screen| screen.contains("❯")),
        "{}",
        viewer.text()
    );
    viewer.send(b"\x1d");
    assert!(
        viewer
            .wait_exit(LOADED_TIMEOUT)
            .is_some_and(|status| status.success())
    );
    assert_eq!(
        std::fs::read_to_string(&older_program).unwrap(),
        older_script,
        "the Attach upgraded devbox"
    );
}

/// Only the machine a start runs on, reached directly, is installed. A start through another
/// machine to one without Facade Framework fails, says so and what installs it, and installs
/// nothing there.
#[cfg(unix)]
#[test]
fn a_start_through_another_machine_installs_nothing_behind_it() {
    let origin = TestHome::new("hop-install-origin");
    let middle = TestHome::new("hop-install-middle");
    let provider = TestHome::new("hop-install-provider");
    install_machine_ssh(
        &[
            ("origin", &origin),
            ("middle", &middle),
            ("provider", &provider),
        ],
        &test_binaries().facade,
    );
    name_machine(&origin, "origin");
    let middle_id = name_machine(&middle, "middle");
    let provider_id = name_machine(&provider, "provider");
    add_saved(&middle, "provider", &provider);
    wait_for_route(&middle, &provider_id, &[&provider_id]);
    add_saved(&origin, "middle", &middle);
    wait_for_route(&origin, &provider_id, &[&middle_id, &provider_id]);

    // Provider loses its installation and its session, so the start must reach it again by SSH.
    provider.kill_home_processes();
    let provider_program = provider.path.join("framework/bin/facade");
    std::fs::remove_file(&provider_program).unwrap();
    std::fs::remove_file(provider.user_home().join(".local/bin/facade")).unwrap();
    assert!(
        wait_until(secs(30), || machine_json(&origin, &provider_id)
            .is_none_or(|row| row.get("route").is_none())),
        "{}",
        origin.daemon_log()
    );

    let started = origin.run_facade(&["start", "-d", "--machine", "provider", "fake"]);
    let said = stderr(&started);
    assert_eq!(started.status.code(), Some(1), "{said}");
    assert!(
        said.starts_with(
            "Error: Could not start \"fake\" on provider. Facade Framework is not installed on "
        ) && said.contains(&format!("; nothing was installed. {INSTALLS_IT}"))
            && !said.contains("download"),
        "{said}"
    );
    assert!(
        !provider_program.exists(),
        "the start installed on provider"
    );
    assert!(provider.hello_result().is_none());
}

/// `machine connect` only wakes the other machine with the Facade Framework it has: an older build
/// connects as it is, and a home without Facade Framework is refused with what installs it, and
/// nothing is installed. `machine add` still installs over its direct route.
#[cfg(unix)]
#[test]
fn a_foreground_connection_installs_nothing() {
    let local = TestHome::new("connect-install-local");
    let older = TestHome::new("connect-install-older");
    let missing = TestHome::new("connect-install-missing");
    install_machine_ssh(
        &[
            ("laptop", &local),
            ("devbox", &older),
            ("staging", &missing),
        ],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    let older_id = name_machine(&older, "devbox");
    name_machine(&missing, "staging");
    for home in [&older, &missing] {
        home.kill_home_processes();
    }
    // The older machine reports an earlier build and then serves with the tested one.
    let older_build = format!("0.0.0+framework.1700000000.{}", "d".repeat(40));
    let older_program = older.path.join("framework/bin/facade");
    let older_script = format!(
        "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '%s\\n' 'facade {older_build}'; exit 0; fi\nexec '{}' \"$@\"\n",
        test_binaries().facade.display()
    );
    std::fs::remove_file(&older_program).unwrap();
    install_script(older_program.parent().unwrap(), "facade", &older_script);
    let missing_program = missing.path.join("framework/bin/facade");
    std::fs::remove_file(&missing_program).unwrap();
    std::fs::remove_file(missing.user_home().join(".local/bin/facade")).unwrap();

    let link = MachineLink::open(&local, "devbox", &older);
    wait_for_route(&local, &older_id, &[&older_id]);
    assert_eq!(
        std::fs::read_to_string(&older_program).unwrap(),
        older_script,
        "connect upgraded devbox"
    );
    drop(link);

    let home = missing.path.to_str().unwrap();
    let refused = local.run_facade(&["machine", "connect", "--home", home, "staging"]);
    let said = stderr(&refused);
    assert_eq!(refused.status.code(), Some(1), "{said}");
    assert!(
        said.contains(&format!(
            "Facade Framework is not installed on staging. 'facade machine connect' can only start \
             an existing installation.\n  Tip: Please install it with 'facade machine add --home \
             {home} staging'."
        )),
        "{said}"
    );
    assert!(!missing_program.exists(), "connect installed on staging");
    assert!(missing.hello_result().is_none());

    // An add over its direct route still installs; the fixture has no download for it.
    let added = local.run_facade(&["machine", "add", "--home", home, "staging"]);
    let said = stderr(&added);
    assert_eq!(added.status.code(), Some(1), "{said}");
    assert!(
        said.contains("Could not install Facade Framework ")
            && said.contains(" manually on staging, please run:"),
        "{said}"
    );
}

/// laptop with a saved connection to devbox, which runs an older build with an agent of its own.
#[cfg(unix)]
struct OlderDevbox {
    local: TestHome,
    devbox: TestHome,
    devbox_id: String,
    /// The tested build, which an upgrade selects.
    current: Value,
    older: String,
    /// devbox's program, which plays the older build.
    program: std::path::PathBuf,
    running: TestAgent,
}

#[cfg(unix)]
impl OlderDevbox {
    fn open(name: &str) -> Self {
        let local = TestHome::new(&format!("{name}-local"));
        let devbox = TestHome::new(&format!("{name}-devbox"));
        install_machine_ssh(
            &[("laptop", &local), ("devbox", &devbox)],
            &test_binaries().facade,
        );
        name_machine(&local, "laptop");
        let devbox_id = name_machine(&devbox, "devbox");
        add_saved(&local, "devbox", &devbox);
        let current = devbox.hello_result().unwrap()["build"].clone();

        // From now on devbox runs an older build, with an agent of its own.
        local.kill_home_processes();
        devbox.kill_home_processes();
        std::fs::remove_dir_all(devbox.path.join("framework/bin")).unwrap();
        let older = format!("0.0.0+framework.1700000000.{}", "d".repeat(40));
        let played = devbox.folder().join("older-build");
        let program = install_script(
            &played,
            "facade",
            &format!(
                "#!/bin/sh\nFACADE_TEST_BUILD='{older}' FACADE_TEST_PROGRAM=\"$0\" exec '{}' \"$@\"\n",
                test_binaries().facade.display()
            ),
        );
        install_program(&played, "facade-mcp", &test_binaries().mcp);
        let selected = devbox
            .command(&program)
            .args(["daemon", "--install-only"])
            .output()
            .unwrap();
        assert!(selected.status.success(), "{}", stderr(&selected));
        let started = devbox
            .command(&program)
            .args(["start", "-d", "--name", "running", "fake"])
            .output()
            .unwrap();
        assert!(started.status.success(), "{}", stderr(&started));
        let running = devbox.started_agent(&stdout(&started));
        assert_eq!(devbox.hello_result().unwrap()["build"], older.as_str());
        Self {
            local,
            devbox,
            devbox_id,
            current,
            older,
            program,
            running,
        }
    }

    /// An agent that ran on devbox's older build, with a session, and ended.
    fn ended_agent(&self, name: &str) -> TestAgent {
        let session = "77bc3b1c-ba9c-41c3-9043-1a5c63e71b77";
        let started = self
            .devbox
            .command(&self.program)
            .args(["start", "-d", "--name", name, "fake"])
            .env("FAKECLI_SESSION", session)
            .output()
            .unwrap();
        assert!(started.status.success(), "{}", stderr(&started));
        let agent = self.devbox.started_agent(&stdout(&started));
        assert!(wait_until(LOADED_TIMEOUT, || self
            .devbox
            .inspect_agent(&agent.address)["agent"]["session"]
            == session));
        let stopped = self
            .devbox
            .command(&self.program)
            .args(["stop", &agent.address])
            .output()
            .unwrap();
        assert!(stopped.status.success(), "{}", stderr(&stopped));
        agent
    }

    /// Opens laptop's session to devbox with a query, which uses the build devbox has.
    fn connect(&self) {
        self.local.run_facade_ok(&["list", "--machine", "devbox"]);
        wait_for_route(&self.local, &self.devbox_id, &[&self.devbox_id]);
    }

    /// devbox's installer selects the tested build, which takes over its services. Without it,
    /// the SSH fixture has no download.
    fn install_succeeds(&self) {
        install_script(
            &self.devbox.folder().join("fixture-bin"),
            "curl",
            &format!(
                "#!/bin/sh\nprintf '%s' \"exec '{}' daemon --takeover\"\nprintf 200\n",
                test_binaries().facade.display()
            ),
        );
    }

    fn start(&self, name: &str) -> std::process::Output {
        self.local
            .run_facade(&["start", "-d", "--machine", "devbox", "--name", name, "fake"])
    }

    fn build(&self) -> Value {
        self.devbox.hello_result().unwrap()["build"].clone()
    }
}

/// A start onto a machine that is already connected but runs an older build first upgrades it
/// over its saved connection, through the installer, which takes over its services; the start then
/// runs there, and the agents already running there keep running.
#[cfg(unix)]
#[test]
fn a_start_upgrades_an_older_machine_it_is_already_connected_to() {
    let machines = OlderDevbox::open("upgrade-connected");
    machines.connect();
    machines.install_succeeds();
    let fresh = machines.start("fresh");
    assert_eq!(
        fresh.status.code(),
        Some(0),
        "{}{}\n{}",
        stdout(&fresh),
        stderr(&fresh),
        machines.devbox.daemon_log()
    );
    assert_eq!(machines.build(), machines.current);
    assert!(
        alive(&machines.running.process),
        "{}",
        machines.devbox.daemon_log()
    );
    assert!(machines.devbox.agent_from_watch("fresh").is_some());
}

/// An upgrade that fails fails the start with the install's own error and runs nothing on the
/// older build. The open session still serves queries and Attach, and a later start tries again.
#[cfg(unix)]
#[test]
fn a_start_whose_upgrade_fails_says_why_and_the_open_session_still_serves() {
    let machines = OlderDevbox::open("upgrade-fails");
    machines.connect();
    let refused = machines.start("fresh");
    let said = stderr(&refused);
    assert_eq!(refused.status.code(), Some(1), "{said}");
    assert!(
        said.contains("Could not download Facade Framework installer.")
            && said.contains(" manually on devbox, run:"),
        "{said}"
    );
    assert_eq!(machines.build(), machines.older.as_str());
    assert!(machines.devbox.agent_from_watch("fresh").is_none());

    let listed = machines.local.run_facade(&["list", "--machine", "devbox"]);
    assert_eq!(listed.status.code(), Some(0), "{}", stderr(&listed));
    assert!(stdout(&listed).contains("running"), "{}", stdout(&listed));
    let mut viewer = TestTerminal::spawn(
        machines
            .local
            .command(&test_binaries().facade)
            .args(["attach", &machines.running.address]),
        100,
        30,
    );
    assert!(
        viewer.wait_for(LOADED_TIMEOUT, |screen| screen.contains("❯")),
        "{}",
        viewer.text()
    );
    viewer.send(b"\x1d");
    assert!(
        viewer
            .wait_exit(LOADED_TIMEOUT)
            .is_some_and(|status| status.success())
    );

    machines.install_succeeds();
    let fresh = machines.start("fresh");
    assert_eq!(fresh.status.code(), Some(0), "{}", stderr(&fresh));
    assert_eq!(machines.build(), machines.current);
    assert!(alive(&machines.running.process));
}

/// A resume onto a machine that is already connected but runs an older build upgrades it first,
/// as a start does, and the agents already running there keep running.
#[cfg(unix)]
#[test]
fn a_resume_upgrades_an_older_machine_it_is_already_connected_to() {
    let machines = OlderDevbox::open("upgrade-resume");
    let ada = machines.ended_agent("Ada");
    machines.connect();
    machines.install_succeeds();
    let resumed = machines.local.run_facade(&["resume", "-d", &ada.address]);
    assert_eq!(
        resumed.status.code(),
        Some(0),
        "{}{}\n{}",
        stdout(&resumed),
        stderr(&resumed),
        machines.devbox.daemon_log()
    );
    assert_eq!(machines.build(), machines.current);
    assert!(
        alive(&machines.running.process),
        "{}",
        machines.devbox.daemon_log()
    );
}

/// A start that joins a weaker connection attempt under way, here a query's, still upgrades the
/// older machine once that attempt connects, rather than running on its build.
#[cfg(unix)]
#[test]
fn a_start_behind_a_query_s_connection_still_upgrades_the_older_machine() {
    let machines = OlderDevbox::open("upgrade-race");
    machines.install_succeeds();
    // laptop's daemon marks when the start waits behind the query's connection.
    machines
        .local
        .start_facade_with(&[("FACADE_TEST_GATES", "marks")]);
    let behind = machines
        .local
        .path
        .join("framework/reached-wake-behind-weaker-attempt");
    // Hold devbox's SSH logins so the query's connection is still under way when the start comes.
    let hold = machines.devbox.folder().join("ssh-hold");
    std::fs::write(&hold, []).unwrap();
    let earlier_attempts = ssh_attempts(&machines.devbox);
    let query = machines
        .local
        .command(&test_binaries().facade)
        .args(["list", "--machine", "devbox"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    assert!(
        wait_until(LOADED_TIMEOUT, || ssh_attempts(&machines.devbox)
            != earlier_attempts),
        "the query did not dial devbox"
    );
    let start = machines
        .local
        .command(&test_binaries().facade)
        .args([
            "start",
            "-d",
            "--machine",
            "devbox",
            "--name",
            "fresh",
            "fake",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert!(
        wait_until(secs(30), || behind.exists()),
        "the start did not wait behind the query's connection: {}",
        machines.local.daemon_log()
    );
    std::fs::remove_file(&hold).unwrap();
    let queried = query.wait_with_output().unwrap();
    assert_eq!(queried.status.code(), Some(0));
    let started = start.wait_with_output().unwrap();
    assert_eq!(
        started.status.code(),
        Some(0),
        "{}{}",
        stdout(&started),
        stderr(&started)
    );
    assert_eq!(machines.build(), machines.current);
    assert!(
        alive(&machines.running.process),
        "{}",
        machines.devbox.daemon_log()
    );
}

/// A resume from another machine starts with that machine's login environment, as a start there
/// does. Where the CLI is not on that PATH, a saved session and an ended agent both say so, with
/// the file the login shell reads, rather than that no session matches.
#[cfg(unix)]
#[test]
fn a_resume_from_another_machine_says_its_cli_is_missing_from_the_login_shell_s_path() {
    const SESSION: &str = "86da4482-2bae-4a45-b193-a5664c19826a";
    let local = TestHome::new("resume-path-local");
    let remote = TestHome::new("resume-path-devbox");
    install_machine_ssh(
        &[("laptop", &local), ("devbox", &remote)],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    let remote_id = name_machine(&remote, "devbox");
    let ada_session = "77bc3b1c-ba9c-41c3-9043-1a5c63e71b77";
    let ada = remote.start_fake_with("Ada", &[("FAKECLI_SESSION", ada_session)]);
    assert!(wait_until(LOADED_TIMEOUT, || remote
        .inspect_agent(&ada.address)["agent"]["session"]
        == ada_session));
    remote.run_facade_ok(&["stop", &ada.address]);
    add_saved(&local, "devbox", &remote);
    // devbox keeps a Claude conversation in its project; its Claude and test CLI entries name
    // a program its login shell's PATH lacks.
    std::fs::write(
        remote.path.join("facade.json"),
        json!({ "clis": {
            "claude": { "type": "claude", "program": "no-such-cli" },
            "fake": { "program": "no-such-cli" },
        } })
        .to_string(),
    )
    .unwrap();
    let project = remote.project.to_str().unwrap();
    let project_name: String = project
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    let history = remote
        .user_home()
        .join(".claude/projects")
        .join(project_name);
    std::fs::create_dir_all(&history).unwrap();
    std::fs::write(
        history.join(format!("{SESSION}.jsonl")),
        format!(
            "{}\n",
            json!({
                "type": "user", "sessionId": SESSION, "cwd": project,
                "message": { "role": "user", "content": "resume this saved conversation" }
            })
        ),
    )
    .unwrap();
    let login_advice = |message: &str| {
        message.contains("was not found on the login shell's PATH in ")
            && message.contains("Facade Framework reads PATH from ")
            && message.contains(" as a login shell without a terminal")
    };

    let saved = connect(&local).call(
        "agent.resume",
        json!({
            "target": {
                "kind": "session", "machine_id": remote_id, "cli": "claude",
                "session": SESSION, "folder": project,
            },
            "size": { "cols": 80, "rows": 24 },
        }),
    );
    assert_eq!(saved["error"]["data"]["reason"], "not_found", "{saved}");
    assert!(
        login_advice(saved["error"]["message"].as_str().unwrap_or_default()),
        "{saved}"
    );
    assert_eq!(
        saved["error"]["data"]["details"]["program_not_on_path"]["program"], "no-such-cli",
        "{saved}"
    );

    let agent = local.run_facade(&["resume", "-d", &ada.address]);
    let said = stderr(&agent);
    assert_eq!(agent.status.code(), Some(1), "{said}");
    assert!(
        said.starts_with(&format!(
            "Error: Could not resume Ada ({}). no-such-cli was not found on PATH. Facade Framework \
             reads PATH from ",
            ada.address
        )) && said.contains(" as a login shell without a terminal"),
        "{said}"
    );
}

#[test]
fn a_foreground_connection_keeps_both_daemons_awake_until_it_closes() {
    let local = TestHome::new("foreground-laptop");
    let remote = TestHome::new("foreground-devbox");
    install_machine_ssh(
        &[("laptop", &local), ("devbox", &remote)],
        &test_binaries().facade,
    );
    let local_id = name_machine(&local, "laptop");
    let remote_id = name_machine(&remote, "devbox");
    let link = MachineLink::open(&local, "devbox", &remote);
    wait_for_route(&local, &remote_id, &[&remote_id]);
    wait_for_route(&remote, &local_id, &[&local_id]);
    let local_daemon = local.daemon_pid().expect("local daemon");
    let remote_daemon = remote.daemon_pid().expect("remote daemon");
    let attempts = ssh_attempts(&remote);

    std::thread::sleep(secs(32));

    assert_eq!(
        local.daemon_pid(),
        Some(local_daemon),
        "{}",
        local.daemon_log()
    );
    assert_eq!(
        remote.daemon_pid(),
        Some(remote_daemon),
        "{}",
        remote.daemon_log()
    );
    assert_eq!(ssh_attempts(&remote), attempts);
    let reverse = remote.run_facade_ok(&["machine", "list"]);
    let table = Table::parse(&reverse);
    let row = table
        .row("Name", "laptop")
        .expect("the foreground peer on the receiving side");
    assert_eq!(table.cell(row, "State"), "Online");
    drop(link);

    local.wait_for_idle_exit();
    remote.wait_for_idle_exit();
    assert_eq!(ssh_attempts(&remote), attempts);
}

#[test]
fn a_saved_watch_keeps_ssh_open_until_detach_and_idle_dials_nothing() {
    let local = TestHome::new("watch-laptop");
    let remote = TestHome::new("watch-devbox");
    install_machine_ssh(
        &[("laptop", &local), ("devbox", &remote)],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    let remote_id = name_machine(&remote, "devbox");
    local.start_fake("Local");
    let worker = remote.start_fake("Remote");
    add_saved(&local, "devbox", &remote);
    let mut viewer = TestTerminal::spawn(
        local
            .command(&test_binaries().facade)
            .args(["attach", &worker.address]),
        100,
        30,
    );
    assert!(viewer.wait_for(LOADED_TIMEOUT, |screen| screen.contains("❯")));
    let attempts = ssh_attempts(&remote);
    std::thread::sleep(secs(32));
    remote.run_facade_ok(&["type", &worker.address, "still attached"]);
    assert!(
        viewer.wait_for(LOADED_TIMEOUT, |screen| screen.contains("still attached")),
        "{}",
        viewer.text()
    );
    assert_eq!(ssh_attempts(&remote), attempts);

    viewer.send(b"\x1d");
    assert!(
        viewer
            .wait_exit(LOADED_TIMEOUT)
            .is_some_and(|status| status.success())
    );
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            machine_json(&local, &remote_id).is_some_and(|machine| machine.get("route").is_none())
        }),
        "the idle saved transport stayed alive: {}",
        local.daemon_log()
    );
    let roster = Table::parse(&local.run_facade_ok(&["machine", "list"]));
    let row = roster
        .row("Name", "devbox")
        .expect("the saved direct route");
    assert_eq!(roster.cell(row, "State"), "Disconnected");
    std::thread::sleep(secs(12));
    assert_eq!(
        ssh_attempts(&remote),
        attempts,
        "the daemon did not dial a disconnected route again"
    );
    assert!(alive(&worker.process));
}

struct MachineLink(Child);

impl MachineLink {
    fn open(home: &TestHome, destination: &str, other: &TestHome) -> Self {
        Self::using(&test_binaries().facade, home, destination, other)
    }

    fn using(program: &Path, home: &TestHome, destination: &str, other: &TestHome) -> Self {
        let log = File::create(home.folder().join(format!("connect-{destination}.log"))).unwrap();
        Self(
            home.command(program)
                .args(["machine", "connect", "--home"])
                .arg(&other.path)
                .arg(destination)
                .stdin(Stdio::null())
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .spawn()
                .unwrap(),
        )
    }
}

impl Drop for MachineLink {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Relays the real handoff between two daemons and records each side of the machine protocol.
struct ObservedMachineLink {
    front_socket: facade_base::paths::ClientSocket,
    peer_socket: facade_base::paths::ClientSocket,
    pumps: Option<[std::thread::JoinHandle<()>; 2]>,
    from_front: std::sync::mpsc::Receiver<ObservedFrame>,
    from_peer: std::sync::mpsc::Receiver<ObservedFrame>,
}

struct ObservedFrame {
    at: Instant,
    body: Value,
}

const LIVE_ADVERTISE_PROBE: u64 = 10_000;

struct AdvertiseProbe {
    allow_live_tables: AtomicBool,
    destination: String,
}

fn advertises_route(frame: &Value, destination: &str) -> bool {
    frame["method"] == "advertise"
        && frame["params"]["machines"].as_array().is_some_and(|rows| {
            rows.iter()
                .any(|row| row["machine_id"] == destination && row["route"] == json!([destination]))
        })
}

fn forwards_call(frame: &Value, operation: &str) -> bool {
    frame["method"] == "forward" && frame["params"]["params"]["op"] == operation
}

impl ObservedMachineLink {
    fn open(front: &TestHome, peer: &TestHome) -> Self {
        Self::bridge(front, peer, None, None)
    }

    fn bridge(
        front: &TestHome,
        peer: &TestHome,
        probe: Option<Arc<AdvertiseProbe>>,
        unanswered_call: Option<&'static str>,
    ) -> Self {
        Self::handoff(
            front,
            peer,
            json!({ "kind": "temporary", "transport": { "kind": "bridge" } }),
            probe,
            None,
            unanswered_call,
        )
    }

    fn handoff(
        front: &TestHome,
        peer: &TestHome,
        arguments: Value,
        probe: Option<Arc<AdvertiseProbe>>,
        legacy_route_error: Option<Value>,
        unanswered_call: Option<&'static str>,
    ) -> Self {
        let mut outgoing = ManualReadClient::open(front);
        let transport = arguments["transport"]["kind"].clone();
        outgoing.send(
            1,
            "call",
            json!({ "op": "machine.connect", "args": arguments }),
        );
        let authorization = outgoing
            .read_frame()
            .unwrap()
            .expect("authorize the handoff");
        assert_eq!(authorization["id"], 1, "{authorization}");
        assert_eq!(
            authorization["result"]["transport"]["kind"], transport,
            "{authorization}"
        );
        let incoming = ManualReadClient::before_hello(peer);
        let front_socket = outgoing.writer.try_clone().unwrap();
        let peer_socket = incoming.writer.try_clone().unwrap();
        let legacy_route_error = legacy_route_error.map(|error| {
            Arc::new((
                std::sync::Mutex::new(std::collections::BTreeSet::new()),
                error,
            ))
        });
        let relay = |mut source: ManualReadClient,
                     mut target: facade_base::paths::ClientSocket,
                     front: bool| {
            let (observed, frames) = std::sync::mpsc::channel();
            let probe = probe.clone();
            let legacy_route_error = legacy_route_error.clone();
            let pump = std::thread::spawn(move || {
                let mut probed = false;
                while let Ok(Some(mut frame)) = source.read_frame() {
                    if let Some((pending, error)) = legacy_route_error.as_deref()
                        && let Some(id) = frame["id"].as_u64()
                    {
                        if front && forwards_call(&frame, "internal.ensure_route") {
                            pending.lock().unwrap().insert(id);
                        } else if !front
                            && frame.get("method").is_none()
                            && pending.lock().unwrap().remove(&id)
                        {
                            frame = json!({ "jsonrpc": "2.0", "id": id, "error": error });
                        }
                    }
                    // The foreground Shell consumes this local handoff result before forwarding.
                    let endpoint_notice = front
                        && matches!(
                            frame["method"].as_str(),
                            Some("connected" | "connect_failed")
                        );
                    let _ = observed.send(ObservedFrame {
                        at: Instant::now(),
                        body: frame.clone(),
                    });
                    let live_table = frame["method"] == "advertise" && frame.get("id").is_none();
                    let control_reply = probe.is_some()
                        && front
                        && frame["id"] == LIVE_ADVERTISE_PROBE
                        && frame.get("method").is_none();
                    let held_table = !front
                        && live_table
                        && probe
                            .as_ref()
                            .is_some_and(|probe| !probe.allow_live_tables.load(Ordering::SeqCst));
                    let dropped_call =
                        front && unanswered_call.is_some_and(|op| forwards_call(&frame, op));
                    if endpoint_notice || control_reply || held_table || dropped_call {
                        continue;
                    }
                    if writeln!(target, "{frame}").is_err() {
                        break;
                    }
                    if !front
                        && live_table
                        && !probed
                        && probe
                            .as_ref()
                            .is_some_and(|probe| advertises_route(&frame, &probe.destination))
                    {
                        // An ID-bearing copy immediately after the live notification is an ordered
                        // barrier. Its error is observed here and never sent to the other Daemon.
                        let mut control = frame;
                        control["id"] = json!(LIVE_ADVERTISE_PROBE);
                        if writeln!(target, "{control}").is_err() {
                            break;
                        }
                        probed = true;
                    }
                }
            });
            (pump, frames)
        };
        let (forward, from_front) = relay(outgoing, peer_socket.try_clone().unwrap(), true);
        let (returning, from_peer) = relay(incoming, front_socket.try_clone().unwrap(), false);
        Self {
            front_socket,
            peer_socket,
            pumps: Some([forward, returning]),
            from_front,
            from_peer,
        }
    }
}

impl Drop for ObservedMachineLink {
    fn drop(&mut self) {
        let _ = self.front_socket.shutdown(std::net::Shutdown::Both);
        let _ = self.peer_socket.shutdown(std::net::Shutdown::Both);
        for pump in self.pumps.take().unwrap() {
            let _ = pump.join();
        }
    }
}

fn observed_frame(
    frames: &std::sync::mpsc::Receiver<ObservedFrame>,
    expected: &str,
    matches: impl FnMut(&Value) -> bool,
) -> Value {
    timed_observed_frame(frames, expected, matches).body
}

fn timed_observed_frame(
    frames: &std::sync::mpsc::Receiver<ObservedFrame>,
    expected: &str,
    mut matches: impl FnMut(&Value) -> bool,
) -> ObservedFrame {
    let deadline = Instant::now() + LOADED_TIMEOUT;
    loop {
        let frame = frames
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|error| panic!("expected {expected}: {error}"));
        if matches(&frame.body) {
            return frame;
        }
    }
}

fn editor_agent_watch(home: &TestHome) -> (DaemonTestClient, Value) {
    let mut viewer = DaemonTestClient::open(home);
    let hello = viewer.hello("ide", DAEMON_API_VERSIONS, json!({}));
    assert_eq!(hello["result"]["api_version"], 1, "{hello}");
    let watch = viewer.request("watch", json!({ "topic": "agents", "args": {} }));
    assert!(watch["result"]["watch"].is_u64(), "{watch}");
    (viewer, watch["result"].clone())
}

fn synced_agent_records(viewer: &DaemonTestClient, watch: &Value, holder_id: &str) -> Value {
    let initial = watch["snapshot"]["machines"].as_array().unwrap();
    let watch = watch["watch"].as_u64().unwrap();
    let mut records = None;
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            let changes = viewer.changes(watch);
            records = initial
                .iter()
                .chain(changes.iter().map(|message| &message["change"]["machine"]))
                .find(|machine| machine["machine_id"] == holder_id && machine["state"] == "synced")
                .map(|machine| machine["agents"].clone());
            records.is_some()
        }),
        "the agents view never synchronized {holder_id}"
    );
    records.unwrap()
}

/// LIFE-2, NET-27, DAPI-19. Existing and new watches show selectable addresses after a
/// remote rename or name collision, even when the affected agent records have not changed.
#[test]
fn agent_watches_refresh_addresses_after_a_machine_rename_or_collision() {
    let origin = TestHome::new("address-origin");
    let intended = TestHome::new("address-intended");
    let replacement = TestHome::new("address-replacement");
    let origin_id = name_machine(&origin, "viewer");
    let intended_id = name_machine(&intended, "workbench");
    let replacement_id = name_machine(&replacement, "workbench");
    let local = origin.start_fake("local");
    origin.run_facade_ok(&["stop", &local.address]);
    let target = intended.start_fake("intended");
    let other = replacement.start_fake("replacement");
    assert_eq!(target.id, other.id);
    let (viewer, watch) = editor_agent_watch(&origin);
    let watch_id = watch["watch"].as_u64().unwrap();
    let short_address = format!("{}@viewer", local.id);
    assert_eq!(watch["snapshot"]["agents"][0]["address"], short_address);

    let _target_link = ObservedMachineLink::open(&origin, &intended);
    let original = synced_agent_records(&viewer, &watch, &intended_id);
    assert_eq!(original[0]["address"], format!("{}@workbench", target.id));

    let mut next_event = 0;
    let mut wait_for_update = |machine_id: &str, agent_id: &str, address: &str| {
        let matches = |agent: &Value| {
            agent["reference"]["machine_id"] == machine_id
                && agent["reference"]["agent_id"] == agent_id
                && agent["address"] == address
        };
        assert!(
            wait_until(LOADED_TIMEOUT, || {
                let changes = viewer.changes(watch_id);
                let found = changes
                    .iter()
                    .enumerate()
                    .skip(next_event)
                    .find(|(_, event)| {
                        let change = &event["change"];
                        if machine_id == origin_id {
                            matches(&change["agent"])
                        } else {
                            change["machine"]["agents"]
                                .as_array()
                                .is_some_and(|agents| agents.iter().any(matches))
                        }
                    });
                if let Some((index, _)) = found {
                    next_event = index + 1;
                }
                found.is_some()
            }),
            "the watch did not publish {address}: {:?}",
            viewer.changes(watch_id)
        );
    };
    let fallback_address = |machine_id: &str, agent_id: &str, name: &str| {
        let mut selector = None;
        assert!(wait_until(LOADED_TIMEOUT, || {
            selector = machine_json(&origin, machine_id).and_then(|row| {
                row["selector"]
                    .as_str()
                    .filter(|value| *value != name)
                    .map(str::to_owned)
            });
            selector.is_some()
        }));
        format!("{agent_id}@{}", selector.unwrap())
    };
    let rename = |home: &TestHome, machine_id: &str, name: &str| {
        home.run_facade_ok(&["machine", "rename", &machine_id.replace('-', ""), name]);
    };

    let _other_link = ObservedMachineLink::open(&origin, &replacement);
    wait_for_route(&origin, &replacement_id, &[&replacement_id]);
    let alternate = fallback_address(&intended_id, &target.id, "workbench");
    wait_for_update(&intended_id, &target.id, &alternate);

    rename(&intended, &intended_id, "renamed");
    let current_address = format!("{}@renamed", target.id);
    wait_for_update(&intended_id, &target.id, &current_address);
    let (new_viewer, new_watch) = editor_agent_watch(&origin);
    let current = synced_agent_records(&new_viewer, &new_watch, &intended_id);
    assert_eq!(current[0]["address"], current_address);
    let text = "message to the refreshed address";
    connect(&origin).call_ok(
        "agent.send",
        json!({ "to": current_address, "text": text, "wait_for": "inbox" }),
    );
    assert!(wait_until(LOADED_TIMEOUT, || intended
        .submitted_messages()
        .iter()
        .any(|message| message.trim_end().ends_with(text))));
    assert!(replacement.submitted_messages().is_empty());

    rename(&replacement, &replacement_id, "viewer");
    let alternate = fallback_address(&origin_id, &local.id, "viewer");
    wait_for_update(&origin_id, &local.id, &alternate);
    rename(&replacement, &replacement_id, "spare");
    wait_for_update(&origin_id, &local.id, &short_address);
    rename(&origin, &origin_id, "renamed-viewer");
    let new_local_address = format!("{}@renamed-viewer", local.id);
    wait_for_update(&origin_id, &local.id, &new_local_address);
    let (_, new_watch) = editor_agent_watch(&origin);
    assert_eq!(
        new_watch["snapshot"]["agents"][0]["address"],
        new_local_address
    );
}

/// NET-55 and DAPI-19: an idle route still syncs all of the holder's records for editor Pins.
#[test]
fn an_idle_route_syncs_active_and_ended_agent_records() {
    let editor = TestHome::new("agent-view-editor");
    let holder = TestHome::new("agent-view-holder");
    name_machine(&editor, "editor");
    let holder_id = name_machine(&holder, "holder");
    let ended = [holder.start_fake("saved"), holder.start_fake("other-saved")];
    for agent in &ended {
        holder.run_facade_ok(&["stop", &agent.address]);
    }
    let live = holder.start_fake("live");
    let (viewer, watch) = editor_agent_watch(&editor);
    let link = ObservedMachineLink::open(&editor, &holder);

    let records = synced_agent_records(&viewer, &watch, &holder_id);
    let records = records.as_array().expect("synced agent records");
    assert_eq!(records.len(), ended.len() + 1, "{records:?}");
    for agent in &ended {
        assert!(
            records.iter().any(|record| {
                record["reference"]["agent_id"] == agent.id && record["state"] == "ended"
            }),
            "{records:?}"
        );
    }
    assert!(
        records.iter().any(|record| {
            record["reference"]["agent_id"] == live.id && record["state"] != "ended"
        }),
        "{records:?}"
    );

    drop(link);
    let watch = watch["watch"].as_u64().unwrap();
    assert!(wait_until(LOADED_TIMEOUT, || {
        viewer.changes(watch).iter().any(|notification| {
            let machine = &notification["change"]["machine"];
            machine["machine_id"] == holder_id && machine["state"] == "unreachable"
        })
    }));
}

/// Machine B (`laptop`) and machine A (`devbox`), each with its own daemon, after B saved A and so
/// opened an on-demand session to it, and nothing else happened.
struct OnDemand {
    b: TestHome,
    a: TestHome,
    b_id: String,
    a_id: String,
    b_daemon: ProcessIdentity,
    a_daemon: ProcessIdentity,
    /// The processes on A serving B's sessions; the session is open while one runs.
    serving: Vec<ProcessIdentity>,
    /// When the last request of the setup returned.
    quiet: Instant,
}

impl OnDemand {
    fn open(name: &str) -> Self {
        let b = TestHome::new(&format!("{name}-laptop"));
        let a = TestHome::new(&format!("{name}-devbox"));
        install_machine_ssh(&[("laptop", &b), ("devbox", &a)], &test_binaries().facade);
        let b_id = name_machine(&b, "laptop");
        let a_id = name_machine(&a, "devbox");
        add_saved(&b, "devbox", &a);
        let quiet = Instant::now();
        let mut serving = Vec::new();
        assert!(
            wait_until(secs(5), || {
                serving = a
                    .processes()
                    .into_iter()
                    .filter(|&pid| command_line_of(pid).contains("machine serve"))
                    .map(process_identity)
                    .collect();
                !serving.is_empty()
            }),
            "no session serves devbox: {}",
            b.daemon_log()
        );
        let daemon = |home: &TestHome| process_identity(home.lock_record("daemon").unwrap().0);
        Self {
            b_daemon: daemon(&b),
            a_daemon: daemon(&a),
            b,
            a,
            b_id,
            a_id,
            serving,
            quiet,
        }
    }

    fn session_open(&self) -> bool {
        self.serving.iter().any(alive)
    }
}

/// When each of `running` stopped running after `from`, polled until all did or `limit` passed.
fn ended_after(
    from: Instant,
    limit: Duration,
    running: &[&dyn Fn() -> bool],
) -> Vec<Option<Duration>> {
    let mut ended = vec![None; running.len()];
    while from.elapsed() < limit && ended.iter().any(Option::is_none) {
        for (end, running) in ended.iter_mut().zip(running) {
            if end.is_none() && !running() {
                *end = Some(from.elapsed());
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    ended
}

/// How long after the session's close the daemon that served it ended. A daemon with no other work
/// stays while its machine session is open, then runs its own 30 idle seconds.
fn daemon_end_after_session(session: Option<Duration>, daemon: Option<Duration>) -> Duration {
    let (Some(session), Some(daemon)) = (session, daemon) else {
        panic!("the session ended {session:?} and the daemon {daemon:?}");
    };
    daemon.saturating_sub(session)
}

/// A and both ends of their on-demand session have been idle about 29 seconds when B's `act`
/// reaches A over it. The session then runs a full 30 seconds again and closes on its own, and A's
/// daemon, which stays while the session is open, ends 30 seconds after the close.
fn an_idle_machine_runs_30_seconds_again_after(name: &str, act: impl FnOnce(&OnDemand)) {
    let machines = OnDemand::open(name);
    std::thread::sleep(secs(27).saturating_sub(machines.quiet.elapsed()));
    assert!(
        alive(&machines.a_daemon) && machines.session_open(),
        "devbox or its session ended within 27 seconds: {}",
        machines.a.daemon_log()
    );
    act(&machines);
    let acted = Instant::now();
    let [daemon, session] = ended_after(
        acted,
        secs(100),
        &[&|| alive(&machines.a_daemon), &|| machines.session_open()],
    )[..] else {
        unreachable!()
    };
    assert!(
        session.is_some_and(|end| end >= Duration::from_millis(29_500) && end <= secs(45)),
        "the session ended {session:?} after laptop's request, not 30 seconds later: {}",
        machines.a.daemon_log()
    );
    let after = daemon_end_after_session(session, daemon);
    assert!(
        after >= secs(28) && after <= secs(45),
        "devbox's daemon ended {after:?} after the session, not 30 seconds later: {}",
        machines.a.daemon_log()
    );
}

/// An agent list query from B renews A's idle time and the session's.
#[test]
fn an_agent_list_query_gives_an_idle_machine_and_its_session_30_seconds_again() {
    an_idle_machine_runs_30_seconds_again_after("renew-list", |machines| {
        machines.b.run_facade_ok(&["list", "--machine", "devbox"]);
    });
}

/// A machine table sync B sends after a change of its own, here its new name, renews A's idle time
/// and both ends of the session as a query does. No call crosses the session, so B's end restarts
/// its timer because it sent the sync.
#[test]
fn a_machine_table_sync_gives_an_idle_machine_and_its_session_30_seconds_again() {
    an_idle_machine_runs_30_seconds_again_after("renew-sync", |machines| {
        let selector = machines.b_id.replace('-', "");
        machines
            .b
            .run_facade_ok(&["machine", "rename", &selector, "laptop-renamed"]);
    });
}

/// With no traffic but its transport's own keepalives, an on-demand session closes on time. Both
/// daemons, with no agent and no other work, stay while it is open, on the end that dialed and on
/// the one serving it, and each ends 30 idle seconds after the close.
#[test]
fn an_idle_on_demand_session_and_idle_daemons_end_on_time() {
    let machines = OnDemand::open("idle-session");
    let [a_daemon, b_daemon, session] = ended_after(
        machines.quiet,
        secs(100),
        &[
            &|| alive(&machines.a_daemon),
            &|| alive(&machines.b_daemon),
            &|| machines.session_open(),
        ],
    )[..] else {
        unreachable!()
    };
    let logs = || format!("{}\n{}", machines.b.daemon_log(), machines.a.daemon_log());
    assert!(
        session.is_some_and(|end| end >= secs(20) && end <= secs(45)),
        "the session ended {session:?} after the last request: {}",
        logs()
    );
    for (what, daemon) in [("devbox's daemon", a_daemon), ("laptop's daemon", b_daemon)] {
        let after = daemon_end_after_session(session, daemon);
        assert!(
            after >= secs(28) && after <= secs(45),
            "{what} ended {after:?} after the session closed, not 30 seconds later: {}",
            logs()
        );
    }
}

/// A connected editor keeps its daemon running with no agent, while the idle on-demand session
/// that daemon opened still closes on its own and the other daemon, with no work, ends after it.
#[test]
fn an_editor_keeps_its_daemon_while_an_idle_on_demand_session_closes() {
    let machines = OnDemand::open("editor-session");
    let mut editor = DaemonTestClient::open(&machines.b);
    let hello = editor.hello("ide", DAEMON_API_VERSIONS, json!({}));
    assert_eq!(hello["result"]["api_version"], 1, "{hello}");
    let [daemon, session] = ended_after(
        machines.quiet,
        secs(100),
        &[&|| alive(&machines.a_daemon), &|| machines.session_open()],
    )[..] else {
        unreachable!()
    };
    assert!(
        session.is_some_and(|end| end >= secs(20) && end <= secs(45)),
        "the session ended {session:?} after the last request: {}",
        machines.b.daemon_log()
    );
    let after = daemon_end_after_session(session, daemon);
    assert!(
        after >= secs(28) && after <= secs(45),
        "devbox's daemon ended {after:?} after the session closed: {}",
        machines.a.daemon_log()
    );
    assert!(alive(&machines.b_daemon), "{}", machines.b.daemon_log());
    let listed = editor.call_ok("machine.list", json!({}));
    assert!(
        machine_in(&listed, &machines.a_id).is_some_and(|row| row.get("route").is_none()),
        "{listed}"
    );
    drop(editor);
    machines.b.wait_for_idle_exit();
}

fn wait_for_route(home: &TestHome, target: &str, hops: &[&str]) {
    assert!(
        wait_until(secs(15), || {
            machine_json(home, target).is_some_and(|row| row["route"] == json!(hops))
        }),
        "expected {target} via {hops:?}, found {:?}; {}",
        machines_json(home),
        home.daemon_log()
    );
}

/// Initial tables are acknowledged after machine hello. Later announcements are id-less.
#[test]
fn initial_and_live_machine_advertisements_route_exact_calls() {
    let origin = TestHome::new("advertise-origin");
    let middle = TestHome::new("advertise-middle");
    let first = TestHome::new("advertise-first");
    let later = TestHome::new("advertise-later");
    install_machine_ssh(
        &[("middle", &middle), ("first", &first), ("later", &later)],
        &test_binaries().facade,
    );
    let origin_id = name_machine(&origin, "origin");
    let middle_id = name_machine(&middle, "middle");
    let first_id = name_machine(&first, "first");
    let later_id = name_machine(&later, "later");
    let initial_run = first.start_fake("worker");
    let later_run = later.start_fake("worker");
    assert_eq!(initial_run.id, later_run.id);
    let _first_link = MachineLink::open(&middle, "first", &first);
    wait_for_route(&middle, &first_id, &[&first_id]);
    assert!(machine_json(&origin, &first_id).is_none());
    assert!(machine_json(&origin, &later_id).is_none());

    let probe = Arc::new(AdvertiseProbe {
        allow_live_tables: AtomicBool::new(false),
        destination: later_id.clone(),
    });
    let bridge = ObservedMachineLink::bridge(&origin, &middle, Some(probe.clone()), None);
    let welcomed = observed_frame(&bridge.from_peer, "authenticated machine hello", |frame| {
        frame["id"] == 0 && frame["result"]["machine_id"] == middle_id
    });
    assert_eq!(welcomed["result"]["api_version"], 1, "{welcomed}");
    let announced = observed_frame(&bridge.from_peer, "ID-bearing initial table", |frame| {
        frame["id"].is_u64() && advertises_route(frame, &first_id)
    });
    let table_id = announced["id"].as_u64().unwrap();
    let receipt = observed_frame(
        &bridge.from_front,
        "correlated initial table success",
        |frame| frame["id"] == table_id && frame.get("method").is_none(),
    );
    assert_eq!(
        receipt,
        json!({"jsonrpc": "2.0", "id": table_id, "result": {}})
    );

    let mut caller = connect(&origin);
    let verify_call = |caller: &mut DaemonTestClient, target: &str, worker: &TestAgent| {
        wait_for_route(&origin, target, &[&middle_id, target]);
        let reference = json!({ "machine_id": target, "agent_id": worker.id });
        let id = caller.send(
            "call",
            json!({ "op": "agent.inspect", "args": { "target": reference } }),
        );
        let forwarded = observed_frame(&bridge.from_front, "the exact routed call", |frame| {
            frame["method"] == "forward" && frame["params"]["params"]["op"] == "agent.inspect"
        });
        assert_eq!(
            forwarded["params"]["route"],
            json!([middle_id, target]),
            "{forwarded}"
        );
        assert_eq!(
            forwarded["params"]["caller"]["machine_id"], origin_id,
            "{forwarded}"
        );
        assert_eq!(
            forwarded["params"]["params"]["args"]["target"], reference,
            "{forwarded}"
        );
        let peer_id = forwarded["id"]
            .as_u64()
            .expect("the forwarded call has an ID");
        let peer = observed_frame(&bridge.from_peer, "the peer's correlated result", |frame| {
            frame["id"] == peer_id && frame.get("method").is_none()
        });
        let answer = caller
            .wait_for_response(id, LOADED_TIMEOUT)
            .expect("the caller receives its answer");
        assert_eq!(answer["id"], id, "{answer}");
        assert_eq!(peer["result"]["agent"]["reference"], reference, "{peer}");
        assert_eq!(
            answer["result"]["agent"]["reference"], reference,
            "{answer}"
        );
        assert_eq!(answer["result"]["agent"]["pid"], worker.pid, "{answer}");
        assert_eq!(process_identity(worker.pid), worker.process);
    };
    // The bridge discards id-less peer tables here, so the initial table owns this route.
    verify_call(&mut caller, &first_id, &initial_run);
    assert!(machine_json(&origin, &later_id).is_none());

    probe.allow_live_tables.store(true, Ordering::SeqCst);
    let _later_link = MachineLink::open(&middle, "later", &later);
    let notification = observed_frame(&bridge.from_peer, "id-less route announcement", |frame| {
        frame.get("id").is_none() && advertises_route(frame, &later_id)
    });
    assert_eq!(notification["jsonrpc"], "2.0", "{notification}");
    wait_for_route(&origin, &later_id, &[&middle_id, &later_id]);
    let rejected = observed_frame(
        &bridge.from_front,
        "the post-announcement barrier",
        |frame| {
            if frame["id"] == LIVE_ADVERTISE_PROBE && frame.get("method").is_none() {
                return true;
            }
            // NET-55 puts the agents snapshot behind the first foreground reply.
            let result = &frame["result"];
            if frame["id"].is_u64()
                && result["watch"] == frame["id"]
                && result["snapshot"]["agents"].is_array()
                && result["snapshot"]["machines"].is_array()
            {
                return false;
            }
            assert!(
                frame.get("result").is_none() && frame.get("error").is_none(),
                "the id-less table received an unexpected response: {frame}"
            );
            false
        },
    );
    assert_eq!(
        rejected,
        json!({ "jsonrpc": "2.0", "id": LIVE_ADVERTISE_PROBE,
                "error": {"code": -32601, "message": "Unexpected machine request.",
                          "data": {"reason": "invalid_argument"}} }),
    );
    verify_call(&mut caller, &later_id, &later_run);
    println!(
        "Initial table {table_id} routed {first_id}. Live notification routed {later_id}. The barrier got the only topology reply."
    );
}

/// Location and CLI queries use the target machine. The remote start creates the worktree from
/// that repository's current HEAD, and both Attach clients reach the same terminal.
#[test]
fn a_remote_start_opens_a_worktree_at_the_remote_head() {
    let local = TestHome::new("worktree-local");
    let remote = TestHome::new("worktree-remote");
    check_remote_worktree(&local, &remote, &test_binaries().fakecli, |_, _, _| {});
}

fn worktree_git(home: &TestHome, folder: &Path, args: &[&str]) -> String {
    let output = home
        .command("git")
        .current_dir(folder)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {}", stderr(&output));
    stdout(&output).trim_end_matches(['\r', '\n']).to_string()
}

// Keep the two real Shell Attach views alive for the optional editor observation.
fn check_remote_worktree(
    local: &TestHome,
    remote: &TestHome,
    worker: &Path,
    observe: impl FnOnce(&str, &Value, [&TestTerminal; 2]),
) {
    let programs = test_binaries();
    let settings = |home: &TestHome, clis: Value| {
        std::fs::write(
            home.path.join("facade.json"),
            json!({ "yolo": true, "clis": clis }).to_string(),
        )
        .unwrap();
    };
    settings(
        local,
        json!({ "laptop-only": { "type": "fake", "command": programs.fakecli } }),
    );
    settings(
        remote,
        json!({
            "devbox-only": {
                "type": "fake", "command": worker,
                "env": { "FAKECLI_STARTS": remote.folder().join("worker-pids") },
            },
            "devbox-missing": { "type": "fake", "command": remote.folder().join("missing-cli") },
        }),
    );
    install_machine_ssh(
        &[("qa-laptop", local), ("devbox", remote)],
        &programs.facade,
    );
    let local_id = name_machine(local, "qa-laptop");
    let remote_id = name_machine(remote, "devbox");

    let git = |folder, args: &[&str]| worktree_git(remote, folder, args);
    let commit = |message: &str| {
        git(
            &remote.project,
            &[
                "-c",
                "user.name=Facade Framework QA",
                "-c",
                "user.email=qa@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                message,
            ],
        );
    };
    git(&remote.project, &["init", "-q", "-b", "main"]);
    commit("initial");
    git(&remote.project, &["switch", "-q", "-c", "remote-base"]);
    commit("current HEAD");
    let head = git(&remote.project, &["rev-parse", "HEAD"]);
    let folder = facade_base::files::real_path(&remote.project).unwrap();
    let remote_home = remote.path.to_str().unwrap();
    let add = local
        .command(&programs.facade)
        .args([
            "machine",
            "add",
            "--home",
            remote_home,
            "-p",
            "2222",
            "devbox",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let captured = std::thread::spawn(move || add.wait_with_output().unwrap());
    assert!(
        wait_until(LOADED_TIMEOUT, || captured.is_finished()),
        "machine add must return captured stdout and stderr while its SSH session stays open"
    );
    let output = captured.join().unwrap();
    let added = stdout(&output);
    assert!(output.status.success(), "{added}\n{}", stderr(&output));
    assert!(added.contains("Saved the connection to"), "{added}");
    let attempts = ssh_attempts(remote);
    assert!(!attempts.is_empty(), "add did not try SSH");
    assert!(
        attempts
            .lines()
            .all(|attempt| attempt.starts_with("batch 2222 ")),
        "add should reuse the existing noninteractive login: {attempts}"
    );
    let status = connect(local).call_ok(
        "daemon.status",
        json!({ "scope": { "kind": "machine", "machine": "devbox" } }),
    );
    assert_eq!(
        real_path(Path::new(status["home"].as_str().unwrap())).unwrap(),
        real_path(&remote.path).unwrap(),
        "the first call immediately reaches the saved machine"
    );
    assert_eq!(
        ssh_attempts(remote),
        attempts,
        "the first operation reuses the saved machine session"
    );
    let machine = machine_json(local, &remote_id).expect("the saved devbox");
    assert_eq!(machine["state"], "online", "{machine}");
    assert_eq!(machine["route"], json!([remote_id]), "{machine}");
    let connection = saved_ssh(
        &machine_json(local, &local_id).unwrap(),
        &local_id,
        &remote_id,
    );
    assert_eq!(connection["state"], "connected");
    assert_eq!(
        connection["transport"]["ssh_args"],
        json!(["-p", "2222", "devbox"])
    );
    assert_eq!(connection["transport"]["remote_home"], remote_home);

    let env = local
        .isolating_env()
        .into_iter()
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut wire = connect(local);
    let local_clis = wire.call_ok("cli.list", json!({ "folder": local.project, "env": env }));
    assert!(
        local_clis["clis"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cli| cli["cli"] == "laptop-only" && cli["available"] == true),
        "{local_clis}"
    );
    let locations = wire.call_ok(
        "location.list",
        json!({ "scope": { "kind": "machine", "machine": "devbox" }, "folders": [folder] }),
    );
    assert!(
        locations["locations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|location| location["path"] == json!(folder) && location["kind"] == "main"),
        "{locations}"
    );
    let available = wire.call_ok(
        "cli.list",
        json!({ "scope": { "kind": "machine", "machine": "devbox" }, "folder": folder, "env": env }),
    );
    let remote_clis = available["clis"].as_array().expect("the remote CLI list");
    assert!(
        !remote_clis.iter().any(|cli| cli["cli"] == "laptop-only"),
        "{available}"
    );
    assert!(
        remote_clis
            .iter()
            .any(|cli| cli["cli"] == "devbox-only" && cli["available"] == true),
        "{available}"
    );
    let missing = remote_clis
        .iter()
        .find(|cli| cli["cli"] == "devbox-missing")
        .expect("a configured CLI");
    assert_eq!(missing["available"], false, "{missing}");
    assert!(
        missing["problem"].as_str().unwrap().contains("missing-cli"),
        "{missing}"
    );

    let observer = local.start_named_fake("observer", &[]);
    let mut relay = McpTestClient::open_configured(local, &observer.id);
    let refused = relay.call(
        "start_agent",
        json!({ "machine": "devbox", "folder": folder, "cli": "laptop-only" }),
    );
    assert_eq!(refused["status"], "failure", "{refused}");
    let problem = refused["message"]
        .as_str()
        .expect("the CLI failure explains available choices");
    assert!(
        problem.contains("laptop-only") && problem.contains("devbox-only"),
        "{refused}"
    );
    assert!(
        remote.agents().is_empty(),
        "the remote machine started nothing"
    );

    let started = local.run_facade_ok(&[
        "start",
        "-d",
        "--machine",
        "devbox",
        "--workdir",
        folder.to_str().unwrap(),
        "--worktree",
        "feat-x",
        "--name",
        "worker",
        "devbox-only",
    ]);
    let address = started_ref(&started);
    assert!(address.ends_with("@devbox"), "{started}");
    let worktree = remote.project.with_extension("worktrees").join("feat-x");
    assert_eq!(git(&worktree, &["branch", "--show-current"]), "feat-x");
    assert_eq!(git(&worktree, &["rev-parse", "HEAD"]), head);
    let inspected = local.inspect_agent(address);
    let agent = &inspected["agent"];
    let worktree = facade_base::files::real_path(&worktree).unwrap();
    assert_eq!(agent["address"], address);
    assert_eq!(agent["reference"]["machine_id"], remote_id);
    assert_eq!(agent["cwd"], worktree.to_str().unwrap());
    assert_eq!(
        started,
        format!(
            "Started worker ({address}) in the background.\nWorktree: {}\n",
            worktree.display()
        )
    );

    let mut first = TestTerminal::spawn(
        local.command(&programs.facade).args(["attach", address]),
        88,
        24,
    );
    let mut second = TestTerminal::spawn(
        remote.command(&programs.facade).args(["attach", address]),
        88,
        24,
    );
    for terminal in [&first, &second] {
        assert!(terminal.wait_for(LOADED_TIMEOUT, |screen| screen.contains("❯")));
    }
    let marker = "typed through the remote worktree";
    first.send(format!("{marker}\r").as_bytes());
    observe(&local_id, agent, [&first, &second]);
    for terminal in [&mut first, &mut second] {
        assert!(
            terminal.wait_for(LOADED_TIMEOUT, |screen| screen.contains(marker)),
            "{}",
            terminal.text()
        );
        terminal.send(b"\x1d");
        assert!(
            terminal
                .wait_exit(LOADED_TIMEOUT)
                .is_some_and(|exit| exit.success())
        );
    }
    assert!(remote.screen(address).contains(marker));

    assert_eq!(
        local.run_facade_ok(&["stop", address]),
        format!("Stopping worker ({address}).\n")
    );
    remote.wait_for_idle_exit();
    local.run_facade_ok(&["list"]);
    let sleeping = wait_for_machine_state(local, &remote_id, "sleeping");
    assert!(sleeping.get("route").is_none(), "{sleeping}");
    let machine_table = local.run_facade(&["machine", "list"]);
    assert_eq!(
        machine_table.status.code(),
        Some(0),
        "{}",
        stderr(&machine_table)
    );
    assert!(
        machine_table.stderr.is_empty(),
        "{}",
        stderr(&machine_table)
    );
    let table = Table::parse(&stdout(&machine_table));
    let row = table.row("Name", "devbox").expect("a saved machine row");
    assert_eq!(table.cell(row, "State"), "Sleeping");
    assert!(
        remote.hello_result().is_none(),
        "machine list leaves the peer asleep"
    );
    let roster = local.agent_list();
    let peer = machine_in(&roster, &remote_id).expect("the saved machine remains listed");
    assert_eq!(peer["state"], "sleeping", "{roster}");
    assert_eq!(peer["status"], "unavailable", "{roster}");
    assert!(
        remote.hello_result().is_none(),
        "a bare roster leaves the peer asleep"
    );

    let status = connect(local).call_ok(
        "daemon.status",
        json!({ "scope": { "kind": "machine", "machine": "devbox" } }),
    );
    assert_eq!(
        real_path(Path::new(status["home"].as_str().unwrap())).unwrap(),
        real_path(&remote.path).unwrap(),
        "naming the saved machine wakes its daemon"
    );
    assert_eq!(remote.hello_result().unwrap()["machine_id"], remote_id);
    wait_for_route(local, &remote_id, &[&remote_id]);
}

/// The same routed worktree and live worker are visible to Shell and to the actual Extension.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
#[ignore = "requires the isolated VS Code bridge and Xvfb display from the editor test runner"]
fn a_remote_worktree_is_shared_by_the_shell_and_editor() {
    let fixture_file = |name: &str| {
        let path = std::path::PathBuf::from(
            std::env::var_os(name)
                .unwrap_or_else(|| panic!("set {name} to the absolute fixture path")),
        );
        assert!(
            path.is_absolute() && path.is_file(),
            "{name} must name an absolute fixture file: {path:?}"
        );
        path
    };
    let node = fixture_file("FACADE_TEST_REMOTE_WORKTREE_NODE");
    let bridge = fixture_file("FACADE_TEST_REMOTE_WORKTREE_BRIDGE");
    let vscode = fixture_file("VSCODE_EXECUTABLE");
    let display =
        std::env::var_os("DISPLAY").expect("run this fixture on the editor runner's Xvfb display");
    let local = TestHome::new("worktree-local");
    let remote = TestHome::new("worktree-remote");
    let git = |args: &[&str]| worktree_git(&local, &local.project, args);
    let tracked = local.project.join("keep.txt");
    let untracked = local.project.join("untracked.txt");
    git(&["init", "-q", "-b", "local-trunk"]);
    std::fs::write(&tracked, b"committed locally\n").unwrap();
    git(&["add", "keep.txt"]);
    git(&[
        "-c",
        "user.name=Facade Framework QA",
        "-c",
        "user.email=qa@example.invalid",
        "commit",
        "-qm",
        "local HEAD",
    ]);
    std::fs::write(&tracked, b"staged local change\n").unwrap();
    git(&["add", "keep.txt"]);
    std::fs::write(&tracked, b"unstaged local change\n").unwrap();
    std::fs::write(&untracked, b"untracked local file\n").unwrap();
    let git_snapshot = || {
        let state: [&[&str]; 6] = [
            &["rev-parse", "HEAD"],
            &["symbolic-ref", "HEAD"],
            &["show-ref"],
            &["status", "--porcelain=v1", "--untracked-files=all"],
            &["ls-files", "--stage"],
            &["worktree", "list", "--porcelain"],
        ];
        (
            state.map(|args| (args, git(args))),
            [&tracked, &untracked].map(|file| std::fs::read(file).unwrap()),
        )
    };
    let local_before = git_snapshot();

    let editor_runtime = local.folder().join("editor-runtime");
    facade_base::files::create_private_folder_all(&editor_runtime).unwrap();
    // Keep the running executable's identity stable if Cargo relinks another test's binaries.
    let worker = remote.folder().join("facade-fakecli");
    copy_executable(&test_binaries().fakecli, &worker);
    check_remote_worktree(&local, &remote, &worker, |origin, agent, shells| {
        let address = agent["address"].as_str().expect("the remote address");
        let pid = agent["pid"].as_u64().expect("the remote PID");
        let cwd = Path::new(agent["cwd"].as_str().expect("the remote cwd"));
        assert_eq!(agent["process"], "running");
        let expected = json!({ "reference": agent["reference"], "pid": pid, "cwd": cwd });
        let proc = Path::new("/proc").join(pid.to_string());
        let check_process = || {
            for home in [&local, &remote] {
                let observed = home.inspect_agent(address);
                for field in ["reference", "pid", "cwd", "process"] {
                    assert_eq!(observed["agent"][field], agent[field], "{address}: {field}");
                }
            }
            assert_eq!(std::fs::read_link(proc.join("cwd")).unwrap(), cwd);
            assert_eq!(
                std::fs::read_link(proc.join("exe")).unwrap(),
                real_path(&worker).unwrap(),
            );
        };
        check_process();

        let marker = "Editor typed into the remote worktree";
        let mut command = local.command(&node);
        command
            .env("VSCODE_EXECUTABLE", &vscode)
            .env("DISPLAY", &display)
            .env("XDG_RUNTIME_DIR", &editor_runtime)
            .env("XDG_DATA_HOME", local.folder().join("editor-data"))
            .env("XDG_CACHE_HOME", local.folder().join("editor-cache"))
            .env("XDG_STATE_HOME", local.folder().join("editor-state"))
            .arg(&bridge)
            .arg(&local.project)
            .arg(&local.path)
            .arg(origin)
            .arg(address)
            .arg(expected.to_string())
            .arg(marker)
            .stdin(Stdio::null());
        if let Some(authority) = std::env::var_os("XAUTHORITY") {
            command.env("XAUTHORITY", authority);
        }
        let output = command.output().expect("launch the isolated editor bridge");
        assert!(
            output.status.success(),
            "{}\n{}",
            stdout(&output),
            stderr(&output)
        );
        println!("remote editor evidence {}", stdout(&output).trim());
        for shell in shells {
            assert!(
                shell.wait_for(LOADED_TIMEOUT, |screen| screen.contains(marker)),
                "{}",
                shell.text()
            );
        }
        assert!(remote.screen(address).contains(marker));
        check_process();
        assert_eq!(
            std::fs::read_to_string(remote.folder().join("worker-pids"))
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            [pid.to_string()],
            "the remote fake CLI launched once at the original PID",
        );
    });
    assert_eq!(
        git_snapshot(),
        local_before,
        "the local Git state and file bytes stayed unchanged"
    );
    assert!(!local.project.with_extension("worktrees").exists());
    println!(
        "both Shell views read the editor input; one original worker PID; local Git snapshot unchanged"
    );
}

fn ssh_attempts(home: &TestHome) -> String {
    std::fs::read_to_string(home.folder().join("ssh-attempts")).unwrap_or_default()
}

#[cfg(all(unix, debug_assertions))]
fn ssh_discovery(home: &TestHome) -> String {
    std::fs::read_to_string(home.folder().join("ssh-discovery")).unwrap_or_default()
}

fn ssh_serves(home: &TestHome) -> String {
    std::fs::read_to_string(home.folder().join("ssh-serves")).unwrap_or_default()
}

fn run_using(home: &TestHome, program: &Path, args: &[&str]) -> std::process::Output {
    home.command(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("could not run Facade Framework")
}

fn run_using_ok(home: &TestHome, program: &Path, args: &[&str]) -> String {
    let output = run_using(home, program, args);
    assert!(
        output.status.success(),
        "{} {args:?}: {}",
        program.display(),
        stderr(&output)
    );
    stdout(&output)
}

/// NET-12, NET-46, NET-47, NET-53, NET-54 and NET-55. Uses the named build artifacts.
#[cfg(unix)]
#[test]
#[ignore = "requires Facade Framework 0.0.1 and 0.0.2 binaries in FACADE_TEST_RELEASE_001 and FACADE_TEST_RELEASE_002"]
fn released_builds_keep_saved_cold_dials_compatible() {
    let release = |name| {
        let path = std::path::PathBuf::from(std::env::var_os(name).expect(name));
        assert!(path.is_absolute() && path.is_file(), "{path:?}");
        path
    };
    let programs = test_binaries();
    let builds = [
        release("FACADE_TEST_RELEASE_001"),
        release("FACADE_TEST_RELEASE_002"),
        programs.facade.clone(),
    ];
    for (caller, peer) in [(0, 1), (1, 0), (0, 2), (2, 0), (1, 2), (2, 1)] {
        let (caller_program, peer_program) = (&builds[caller], &builds[peer]);
        let front = TestHome::new("released-caller");
        let remote = TestHome::new("released-peer");
        install_machine_ssh_with_programs(&[
            ("caller", &front, caller_program),
            ("peer", &remote, peer_program),
        ]);
        run_using_ok(&front, caller_program, &["machine", "list"]);
        run_using_ok(&remote, peer_program, &["machine", "list"]);
        let caller_hello = front.hello_result().unwrap();
        let peer_hello = remote.hello_result().unwrap();
        assert_eq!(caller_hello["api_version"], 1);
        assert_eq!(peer_hello["api_version"], 1);
        let caller_build = caller_hello["build"].as_str().unwrap();
        let peer_build = peer_hello["build"].as_str().unwrap();
        assert_eq!(
            facade_base::compare_builds(caller_build, peer_build),
            Some(caller.cmp(&peer)),
            "{caller_build} versus {peer_build}"
        );
        let caller_id = caller_hello["machine_id"].as_str().unwrap();
        let peer_id = peer_hello["machine_id"].as_str().unwrap();
        // Save a route through v1 so setup can keep each home's original installed build.
        let link = ObservedMachineLink::handoff(
            &front,
            &remote,
            json!({
                "kind": "saved",
                "transport": { "kind": "ssh", "ssh_destination": "peer", "remote_home": remote.path },
                "expected_machine_id": peer_id,
            }),
            None,
            None,
            None,
        );
        observed_frame(&link.from_front, "saved connection", |frame| {
            frame["method"] == "connected"
        });
        drop(link);
        front.kill_home_processes();

        let selector = peer_id.replace('-', "");
        let result = run_using(&front, caller_program, &["list", "--machine", &selector]);
        let said = stderr(&result);
        if caller > peer {
            assert!(
                result.status.success(),
                "{caller_build} → {peer_build}: {said}"
            );
            let caller_selector = caller_id.replace('-', "");
            run_using_ok(
                &remote,
                peer_program,
                &["list", "--machine", &caller_selector],
            );
            assert!(
                ssh_attempts(&front).is_empty(),
                "the older peer reused the open link"
            );
            for (home, holder) in [(&front, peer_id), (&remote, caller_id)] {
                let (viewer, watch) = editor_agent_watch(home);
                assert_eq!(synced_agent_records(&viewer, &watch, holder), json!([]));
            }
        } else {
            assert_eq!(result.status.code(), Some(1), "{said}");
            assert!(said.contains("newer than local build"), "{said}");
        }
        assert_eq!(remote.hello_result().unwrap()["build"], peer_build);
        assert_eq!(ssh_attempts(&remote).lines().count(), 1);
        println!(
            "v1 cold dial {caller_build} → {peer_build} returned {:?}",
            result.status.code()
        );

        if caller == 2 || peer == 2 {
            front.kill_home_processes();
            let reopened = TestHome::new("reopen-released-store");
            let source = front.path.join("framework");
            let target = reopened.path.join("framework");
            std::fs::create_dir_all(&target).unwrap();
            for file in ["facade.db", "facade.db-wal"] {
                if source.join(file).is_file() {
                    std::fs::copy(source.join(file), target.join(file)).unwrap();
                }
            }
            // The other build opens the stopped store using its own launcher and service.
            run_using_ok(&reopened, peer_program, &["machine", "list"]);
            let hello = reopened.hello_result().unwrap();
            assert_eq!(hello["machine_id"], caller_id);
            assert_eq!(hello["build"], peer_build);
            let local = machine_json(&reopened, caller_id).expect("the reopened local roster row");
            let connection = saved_ssh(&local, caller_id, peer_id);
            assert_eq!(connection["transport"]["ssh_destination"], "peer");
            println!("store from {caller_build} reopened by {peer_build}");
        }
    }
}

/// START-63: a pending launch's progress is relayed over the same two-hop machine route.
#[test]
#[cfg_attr(
    not(debug_assertions),
    ignore = "uses a smaller startup limit in the test daemon"
)]
fn queued_start_progress_reaches_its_caller_through_a_machine() {
    startup_progress_through(None);
}

/// START-63 and ENG-9: an actual prior build recognizes the start and replies to the new
/// progress request with method_not_found. The original start still succeeds.
#[cfg(unix)]
#[test]
#[ignore = "requires the 0.0.3 facade program in FACADE_TEST_RELEASE_003"]
fn a_prior_intermediary_ignores_startup_progress_and_keeps_the_start() {
    let path = std::env::var_os("FACADE_TEST_RELEASE_003").expect("FACADE_TEST_RELEASE_003");
    startup_progress_through(Some(Path::new(&path)));
}

fn startup_progress_through(prior: Option<&Path>) {
    let first = TestHome::new("start-progress-origin");
    let middle = TestHome::new("start-progress-middle");
    let target = TestHome::new("start-progress-target");
    std::fs::write(
        target.path.join("facade.json"),
        json!({ "clis": { "fake": { "type": "fake", "program": test_binaries().fakecli } } })
            .to_string(),
    )
    .unwrap();
    name_machine(&first, "source");
    let middle_id = if let Some(program) = prior {
        run_using_ok(&middle, program, &["daemon", "--detach"]);
        let hello = middle.hello_result().unwrap();
        assert!(
            hello["build"].as_str().unwrap().contains("05c12ec94"),
            "{hello}"
        );
        hello["machine_id"].as_str().unwrap().to_owned()
    } else {
        name_machine(&middle, "middle")
    };
    target.start_facade_with(&[("FACADE_TEST_START_LIMIT", "2")]);
    let target_id = name_machine(&target, "target");
    let _origin = ObservedMachineLink::open(&first, &middle);
    let relay = ObservedMachineLink::open(&middle, &target);
    wait_for_route(&first, &target_id, &[&middle_id, &target_id]);
    let size = json!({ "cols": 80, "rows": 24 });
    let mut hold = connect(&target);
    let starts: Vec<u64> = (0..2)
        .map(|slot| {
            hold.send(
                "call",
                json!({
                    "op": "agent.start", "args": {
                        "cli": "fake", "folder": target.project, "size": size,
                        "name": format!("using-slot-{slot}"),
                        "env": { "FAKECLI_MCP_DELAY_MS": "120000" },
                    }
                }),
            )
        })
        .collect();
    let mut holders = Vec::new();
    for id in starts {
        let reply = hold.wait_for_response(id, LOADED_TIMEOUT).unwrap();
        holders.push(
            reply["result"]["agent"]["reference"]["agent_id"]
                .as_str()
                .unwrap_or_else(|| panic!("expected one of the starting agents: {reply}"))
                .to_owned(),
        );
    }

    let mut client = connect(&first);
    let mut observer = connect(&first);
    let call = client.send("call", json!({
        "op": "agent.start", "args": {
            "cli": "fake", "name": "waiting-for-target", "folder": target.project, "size": size,
            "scope": { "kind": "machine", "machine": format!("id:{}", target_id.replace('-', "")) },
            "request_id": "queued-start-through-intermediary",
        }
    }));
    let forwarded = observed_frame(&relay.from_front, "the routed launch", |frame| {
        frame["params"]["params"]["args"]["request_id"] == "queued-start-through-intermediary"
    });
    let notice = observed_frame(
        &relay.from_peer,
        "the separated progress request",
        |frame| frame["method"] == "start_queued",
    );
    assert_eq!(
        notice["params"],
        json!({ "id": forwarded["id"], "limit": 2 })
    );
    assert_ne!(notice["id"], forwarded["id"]);
    let progress_reply = observed_frame(&relay.from_front, "the reply to progress", |frame| {
        frame["id"] == notice["id"] && frame.get("method").is_none()
    });
    if prior.is_some() {
        assert_eq!(progress_reply["error"]["code"], -32601, "{progress_reply}");
    } else {
        assert_eq!(progress_reply["result"], json!({}), "{progress_reply}");
        assert!(wait_until(secs(5), || client.start_notices()
            == [json!({ "id": call, "limit": 2 })]));
    }
    assert!(observer.call_ok("agent.list", json!({})).is_object());
    assert!(observer.start_notices().is_empty());
    assert!(target.listed_agent("waiting-for-target").is_none());
    target.run_facade_ok(&["stop", &holders[0]]);
    let final_reply = client.wait_for_response(call, LOADED_TIMEOUT).unwrap();
    assert_eq!(
        final_reply["result"]["agent"]["name"], "waiting-for-target",
        "{final_reply}"
    );
    if prior.is_some() {
        assert!(client.start_notices().is_empty());
    }
}

/// DAPI-6 and DAPI-21: a routed stop reports the complete acceptance before its final reply.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the debug keeper gate")]
fn stop_progress_reaches_its_caller_through_a_machine() {
    stop_progress_through(None);
}

/// DAPI-6, DAPI-13 and DAPI-21: older machines keep their final stop receipt and actual list.
#[cfg(unix)]
#[test]
#[ignore = "requires the 0.0.2 and 0.0.3 facade programs in FACADE_TEST_RELEASE_002 and FACADE_TEST_RELEASE_003"]
fn prior_machines_keep_their_final_stop_receipt() {
    for (release, revision) in [
        ("FACADE_TEST_RELEASE_002", "6c0af2e00"),
        ("FACADE_TEST_RELEASE_003", "05c12ec94"),
    ] {
        let prior = std::path::PathBuf::from(std::env::var_os(release).expect(release));
        stop_progress_through(Some((&prior, revision)));
        legacy_local_stops(&prior, revision);
        println!(
            "{release} {revision}: old holder, intermediary, list and Shell kept their respective receipts"
        );
    }
}

fn stop_progress_through(prior: Option<(&Path, &str)>) {
    let source = TestHome::new("stop-progress-source");
    let middle = TestHome::new("stop-progress-middle");
    let target = TestHome::new("stop-progress-target");
    let middle_id = if let Some((program, revision)) = prior {
        middle.add_custom_cli("probe", &test_binaries().fakecli);
        run_using_ok(
            &middle,
            program,
            &["start", "-d", "-n", "old-holder", "probe"],
        );
        let hello = middle.hello_result().unwrap();
        assert!(
            hello["build"].as_str().unwrap().contains(revision),
            "{hello}"
        );
        hello["machine_id"].as_str().unwrap().to_owned()
    } else {
        name_machine(&middle, "middle")
    };

    name_machine(&source, "source");
    target.start_facade_with(&[("FACADE_TEST_GATES", "before-keeper-stop")]);
    let target_id = name_machine(&target, "target");
    let _origin = ObservedMachineLink::open(&source, &middle);
    let relay = ObservedMachineLink::open(&middle, &target);
    wait_for_route(&source, &target_id, &[&middle_id, &target_id]);
    let local = source.start_fake("local-worker");
    let remote = target.start_fake("remote-worker");
    assert!(wait_until(LOADED_TIMEOUT, || source
        .listed_agent("remote-worker")
        .is_some()));
    let mut client = connect(&source);
    let call = client.send(
        "call",
        json!({"op": "agent.stop", "args": {"selection": {
            "kind": "targets", "targets": [&local.address, &remote.address]
        }}}),
    );

    let forwarded = observed_frame(&relay.from_front, "the forwarded stop", |frame| {
        forwards_call(frame, "agent.stop")
    });
    let notice = observed_frame(&relay.from_peer, "the holder's stop progress", |frame| {
        frame["method"] == "stop_accepted"
    });
    assert_eq!(notice["params"]["id"], forwarded["id"]);
    assert_ne!(notice["id"], forwarded["id"]);
    assert_eq!(notice["params"]["result"]["items"][0]["status"], "accepted");
    let progress_reply =
        observed_frame(&relay.from_front, "the separate progress reply", |frame| {
            frame.get("method").is_none() && frame["id"] == notice["id"]
        });
    assert!(source.listed_agent("remote-worker").is_none());
    assert!(alive(&remote.process));
    let remote_status = if prior.is_some() {
        assert_eq!(progress_reply["error"]["code"], -32601, "{progress_reply}");
        assert!(middle.listed_agent("remote-worker").is_some());
        assert!(client.stop_notices().is_empty());
        "ended"
    } else {
        assert_eq!(progress_reply["result"], json!({}), "{progress_reply}");
        assert!(middle.listed_agent("remote-worker").is_none());
        assert!(wait_until(LOADED_TIMEOUT, || client.stop_notices().len() == 1));
        assert_eq!(
            client.stop_notices()[0]["result"]["items"][1]["status"],
            "accepted"
        );
        "accepted"
    };

    target.release_gate("before-keeper-stop");
    let reply = client.wait_for_response(call, LOADED_TIMEOUT).unwrap();
    assert_eq!(reply["result"]["items"][1]["status"], "stopped", "{reply}");
    assert_eq!(
        reply["result"]["items"][1]["agent"]["state"], "ended",
        "{reply}"
    );
    let receipts = client.stop_notices();
    assert_eq!(receipts.len(), 1, "{receipts:?}");
    assert_eq!(receipts[0]["id"], call);
    let items = receipts[0]["result"]["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["status"], "accepted");
    assert_eq!(items[1]["status"], remote_status);
    assert!(!alive(&remote.process));

    if let Some((program, revision)) = prior {
        let old_address = middle.listed_agent("old-holder").unwrap()["address"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            source
                .run_facade_ok(&["stop", &old_address])
                .starts_with("Stopped old-holder ")
        );
        let caller = source.start_fake("mcp-caller");
        run_using_ok(&middle, program, &["start", "-d", "-n", "old-mcp", "probe"]);
        let listed = middle.listed_agent("old-mcp").unwrap();
        let address = listed["address"].as_str().unwrap();
        let mut mcp = McpTestClient::open(&source, &caller.id);
        let stopped = mcp.call("stop_agent", json!({"agent": address}));
        assert_eq!(stopped["status"], "success", "{stopped}");
        assert_eq!(stopped["data"], json!({"id": address, "state": "ended"}));
        middle.wait_for_agent_end("old-mcp");
        drop(mcp);
        let hello = middle.hello_result().unwrap();
        assert!(
            hello["build"].as_str().unwrap().contains(revision),
            "{hello}"
        );
    }
}

#[cfg(unix)]
fn legacy_local_stops(prior: &Path, revision: &str) {
    use facade_base::api_v1::{daemon as wire, daemon_client::DaemonClient};
    use facade_base::time::iso_now;

    let newer = TestHome::new("old-shell-local-stop");
    newer.start_facade_with(&[("FACADE_TEST_GATES", "before-keeper-stop")]);
    let old_shell_version = run_using_ok(&newer, prior, &["--version"]);
    assert!(old_shell_version.contains(revision), "{old_shell_version}");
    let agent = newer.start_fake("old-shell-worker");
    let started_at = iso_now();
    let before = newer.hello_result().unwrap();
    let mut old_shell = newer
        .command(prior)
        .args(["stop", &agent.address])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let source_pid = old_shell.id();
    newer.wait_for_gate("before-keeper-stop");
    let observed_at = iso_now();
    let waiting = newer.hello_result().unwrap();
    assert!(old_shell.try_wait().unwrap().is_none());
    assert!(alive(&agent.process));
    let mut terminal = connect(&newer);
    let repeat = terminal.send(
        "call",
        json!({"op":"agent.stop", "args":{
            "selection":{"kind":"targets", "targets":[&agent.address]}
        }}),
    );
    assert!(wait_until(LOADED_TIMEOUT, || terminal.stop_notices().len() == 1));
    let accepted = terminal.stop_notices()[0].clone();
    assert_eq!(accepted["id"], repeat);
    assert_eq!(
        accepted["result"]["items"][0]["agent"]["name"],
        "old-shell-worker"
    );
    newer.release_gate("before-keeper-stop");
    let reply = old_shell.wait_with_output().unwrap();
    assert!(reply.status.success(), "{}", stderr(&reply));
    assert_eq!(
        stdout(&reply).trim(),
        format!("Stopped old-shell-worker ({}).", agent.address)
    );
    let final_reply = terminal.wait_for_response(repeat, LOADED_TIMEOUT).unwrap();
    let item = &final_reply["result"]["items"][0];
    assert_eq!(item["status"], "stopped", "{item}");
    assert_eq!(item["agent"]["name"], "old-shell-worker", "{item}");
    let ended = newer.inspect_agent(&agent.address);
    assert_eq!(item["exit"], ended["agent"]["exit"], "{item}");
    assert!(!alive(&agent.process));
    let after = newer.hello_result().unwrap();
    for hello in [&waiting, &after] {
        assert_eq!(hello["build"], before["build"]);
        assert_eq!(hello["pid"], before["pid"]);
    }
    println!(
        "{}",
        json!({ "direction": "old Shell to newer daemon", "source_build": old_shell_version.trim(),
            "source_pid": source_pid, "admission": accepted, "final_dapi": item,
            "started_at": started_at, "while_waiting_at": observed_at, "finished_at": iso_now(),
            "before": {"build":before["build"],"pid":before["pid"]},
            "while_waiting": {"build":waiting["build"],"pid":waiting["pid"]},
            "after": {"build":after["build"],"pid":after["pid"]},
            "receipt": stdout(&reply).trim() })
    );

    let older = TestHome::new("new-shell-local-stop");
    older.add_custom_cli("probe", &test_binaries().fakecli);
    run_using_ok(
        &older,
        prior,
        &["start", "-d", "-n", "direct-client", "probe"],
    );
    let first = older.listed_agent("direct-client").unwrap();
    let before = older.hello_result().unwrap();
    assert!(
        before["build"].as_str().unwrap().contains(revision),
        "{before}"
    );
    let started_at = iso_now();
    let mut direct = DaemonClient::connect(
        &older.daemon_socket(),
        Instant::now() + LOADED_TIMEOUT,
        &mut |_| true,
    )
    .unwrap()
    .expect("the old local daemon's v1 socket");
    let receipt = direct
        .call_stop(wire::StopArgs {
            selection: wire::StopSelection::Targets {
                targets: vec![wire::AgentTarget::Selector(
                    first["address"].as_str().unwrap().into(),
                )],
            },
        })
        .unwrap();
    assert!(matches!(
        receipt.items[0].outcome,
        wire::StopAcceptance::Ended { .. }
    ));
    older.wait_for_agent_end("direct-client");
    let first_end = older.inspect_agent(first["address"].as_str().unwrap());
    let wire::StopAcceptance::Ended { exit } = &receipt.items[0].outcome else {
        unreachable!("a legacy local daemon only sends the final stop response");
    };
    assert_eq!(json!(exit), first_end["agent"]["exit"]);
    let after = older.hello_result().unwrap();
    assert_eq!(after["build"], before["build"]);
    assert_eq!(after["pid"], before["pid"]);
    println!(
        "{}",
        json!({ "direction": "candidate v1 client directly to old daemon", "source_build": facade_base::build_id(),
            "source_pid": std::process::id(), "exit": exit,
            "started_at": started_at, "finished_at": iso_now(),
            "before": {"build":before["build"],"pid":before["pid"]},
            "after": {"build":after["build"],"pid":after["pid"]}, "receipt": "ended" })
    );
    drop(direct);

    run_using_ok(
        &older,
        prior,
        &["start", "-d", "-n", "takeover-worker", "probe"],
    );
    let second = older.listed_agent("takeover-worker").unwrap();
    let address = second["address"].as_str().unwrap();
    let before = older.hello_result().unwrap();
    let started_at = iso_now();
    let shell = older
        .command(&test_binaries().facade)
        .args(["stop", address])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let source_pid = shell.id();
    let output = shell.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let reply = stdout(&output);
    assert!(reply.starts_with("Stopping takeover-worker "), "{reply}");
    let after = older.hello_result().unwrap();
    assert_eq!(after["build"], facade_base::build_id());
    assert_ne!(after["pid"], before["pid"]);
    older.wait_for_agent_end("takeover-worker");
    println!(
        "{}",
        json!({ "direction": "candidate Shell default local entry", "source_build": facade_base::build_id(),
            "source_pid": source_pid,
            "started_at": started_at, "finished_at": iso_now(),
            "before": {"build":before["build"],"pid":before["pid"]},
            "after": {"build":after["build"],"pid":after["pid"]}, "receipt": reply.trim() })
    );
}

/// Each independently compiled Facade Framework build dials the other and forwards input.
#[test]
#[ignore = "requires the separately built Facade Framework CLI in FACADE_TEST_FRAMEWORK_PEER"]
fn two_framework_builds_cold_dial_each_other() {
    let peer = std::path::PathBuf::from(
        std::env::var_os("FACADE_TEST_FRAMEWORK_PEER").expect("the peer Facade Framework artifact"),
    );
    let programs = test_binaries();
    assert!(peer.is_absolute() && peer.is_file() && peer != programs.facade);

    for (caller, holder) in [
        (programs.facade.as_path(), peer.as_path()),
        (peer.as_path(), programs.facade.as_path()),
    ] {
        let source = TestHome::new("cold-caller");
        let remote = TestHome::new("cold-holder");
        install_machine_ssh_with_programs(&[
            ("caller", &source, caller),
            ("holder", &remote, holder),
        ]);
        let start_machine = |program: &Path, home: &TestHome, name: &str| {
            run_using_ok(home, program, &["machine", "list"]);
            let hello = home
                .hello_result()
                .expect("the Facade Framework daemon is listening");
            assert_eq!(hello["api_version"], 1, "{hello}");
            let id = hello["machine_id"].as_str().unwrap();
            run_using_ok(home, program, &["machine", "rename", id, name]);
            hello["build"].as_str().unwrap().to_owned()
        };
        assert_ne!(
            start_machine(caller, &source, "caller"),
            start_machine(holder, &remote, "holder"),
            "provide a different Facade Framework build ID"
        );
        remote.add_custom_cli("qa-fake", &programs.fakecli);
        let started = run_using_ok(
            &remote,
            holder,
            &["start", "-d", "-n", "PeerWorker", "qa-fake"],
        );
        let address = started_ref(&started);
        let kept = remote.started_agent(&started);
        assert!(address.ends_with("@holder"), "{started}");
        assert!(wait_for_screen_text(&remote, address, "❯"));

        let home = remote.path.to_str().unwrap();
        let added = run_using_ok(
            &source,
            caller,
            &["machine", "add", "--home", home, "holder"],
        );
        assert!(added.contains("Saved the connection to holder."), "{added}");
        source.wait_for_idle_exit();
        let before = ssh_attempts(&remote);
        assert!(!before.is_empty());
        assert!(source.hello_result().is_none());
        assert!(alive(&kept.process));

        let output = run_using_ok(&source, caller, &["list", "--machine", "holder"]);
        let table = Table::parse(&output);
        let reference_column = if caller == peer && table.header.iter().any(|label| label == "REF")
        {
            "REF"
        } else {
            "Reference"
        };
        assert_eq!(table.column(reference_column), [address], "{output}");
        assert_eq!(table.column("Name"), ["PeerWorker"], "{output}");
        assert!(
            ssh_attempts(&remote).len() > before.len(),
            "cold lookup did not dial SSH"
        );
        let receipt = run_using_ok(&source, caller, &["type", address, "mixed-build hello"]);
        assert_eq!(
            receipt,
            format!("Typed into PeerWorker ({address})'s terminal.\n")
        );
        assert!(wait_for_screen_text(&remote, address, "mixed-build hello"));
        assert!(alive(&kept.process));
    }
}

#[test]
fn bare_agent_names_find_peers_over_a_saved_route() {
    saved_route_agent_names(&test_binaries().facade);
}

#[test]
#[ignore = "requires the separately built 146 Facade Framework CLI in FACADE_TEST_FRAMEWORK_PEER"]
fn bare_agent_names_find_a_146_peer_over_a_saved_route() {
    let peer = std::path::PathBuf::from(
        std::env::var_os("FACADE_TEST_FRAMEWORK_PEER").expect("the 146 Facade Framework artifact"),
    );
    assert!(peer.is_absolute() && peer.is_file() && peer != test_binaries().facade);
    assert!(
        std::fs::read(&peer).unwrap() != std::fs::read(&test_binaries().facade).unwrap(),
        "provide a separately built 146 program"
    );
    saved_route_agent_names(&peer);
}

/// An unqualified name uses the same passive reach as the roster. Automatic naming only looks
/// at agents already visible, and a name containing "@" can match both ways.
fn saved_route_agent_names(holder: &Path) {
    let caller = TestHome::new("saved-name-caller");
    let remote = TestHome::new("saved-name-holder");
    let programs = test_binaries();
    install_machine_ssh_with_programs(&[
        ("caller", &caller, &programs.facade),
        ("holder", &remote, holder),
    ]);
    name_machine(&caller, "caller");
    let caller_hello = caller.hello_result().unwrap();

    run_using_ok(&remote, holder, &["machine", "list"]);
    let holder_hello = remote.hello_result().unwrap();
    let holder_id = holder_hello["machine_id"].as_str().unwrap();
    run_using_ok(&remote, holder, &["machine", "rename", holder_id, "holder"]);
    assert_eq!(caller_hello["api_version"], 1);
    assert_eq!(holder_hello["api_version"], 1);
    let holder_pid = holder_hello["pid"].clone();

    remote.add_custom_cli("qa-fake", &programs.fakecli);
    let start_remote = |name| {
        let out = run_using_ok(&remote, holder, &["start", "-d", "-n", name, "qa-fake"]);
        started_ref(&out).to_owned()
    };
    let worker = start_remote("PeerWorker");
    let literal = start_remote("Literal@unlisted");
    let remote_pixel = start_remote("Pixel@caller");
    add_saved(&caller, "holder", &remote);
    assert!(!ssh_attempts(&remote).is_empty());
    caller.kill_home_processes();
    assert_eq!(remote.hello_result().unwrap()["pid"], holder_pid);

    let attempts = ssh_attempts(&remote);
    caller.run_facade_ok(&["start", "-d", "fake"]);
    assert_eq!(
        ssh_attempts(&remote),
        attempts,
        "automatic naming dialed SSH"
    );
    caller.kill_home_processes();

    for (selector, address) in [("PeerWorker", worker), ("Literal@unlisted", literal)] {
        let before = ssh_serves(&remote);
        let inspected = connect(&caller).call_ok("agent.inspect", json!({ "target": selector }));
        assert_eq!(inspected["agent"]["address"], address, "{inspected}");
        assert_eq!(
            ssh_serves(&remote),
            format!("{before}no-start\n"),
            "{selector}"
        );
        caller.kill_home_processes();
    }

    let local_pixel = caller.start_named_fake("Pixel", &[]);
    let before = ssh_serves(&remote);
    let refused = connect(&caller).call("agent.inspect", json!({ "target": "Pixel@caller" }));
    assert_eq!(error_reason(&refused), "ambiguous_reference", "{refused}");
    let candidates = refused["error"]["data"]["details"]["candidates"]
        .as_array()
        .unwrap();
    assert_eq!(candidates.len(), 2, "{refused}");
    assert!(
        candidates.contains(&json!(local_pixel.address)),
        "{refused}"
    );
    assert!(candidates.contains(&json!(remote_pixel)), "{refused}");
    assert_eq!(ssh_serves(&remote), format!("{before}no-start\n"));
    assert_eq!(remote.hello_result().unwrap()["pid"], holder_pid);
    println!(
        "API v1 caller {} and holder {} resolved names over the passive saved route; holder daemon kept PID {holder_pid}",
        programs.facade.display(),
        holder.display(),
    );
}

/// SEC-47, SEC-37: the key edit command takes one machine's edit and nothing else, and a full ID
/// that is not listed still has its lines revoked here. It stands outside `authorization`, whose
/// helpers it uses, so that an acceptance case can name it.
#[cfg(unix)]
#[test]
fn sec_47_the_key_edit_command_takes_one_machine_s_edit_and_nothing_else() {
    authorization::take_one_machine_s_key_edit_and_nothing_else();
}

#[cfg(unix)]
mod authorization {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    struct Keys {
        authorized: PathBuf,
        initial: String,
        host_key: String,
        known_hosts: PathBuf,
        initial_trust: String,
    }

    fn generate(home: &TestHome, path: &Path) -> String {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let result = home
            .command("/usr/bin/ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(path)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", stderr(&result));
        fs::read_to_string(path.with_extension("pub")).unwrap()
    }

    fn keys(home: &TestHome) -> Keys {
        let initial = generate(home, &home.folder().join("existing-login-key"));
        let host_key = generate(
            home,
            &home.folder().join("ssh-host-keys/ssh_host_ed25519_key"),
        );
        let ssh = home.user_home().join(".ssh");
        fs::create_dir(&ssh).unwrap();
        fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).unwrap();
        let authorized = ssh.join("authorized_keys");
        fs::write(&authorized, &initial).unwrap();
        fs::set_permissions(&authorized, fs::Permissions::from_mode(0o600)).unwrap();
        let known_hosts = ssh.join("known_hosts");
        let initial_trust = format!("qa-other.invalid {host_key}");
        fs::write(&known_hosts, &initial_trust).unwrap();
        fs::set_permissions(&known_hosts, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(home.folder().join("ssh-password-only"), []).unwrap();
        Keys {
            authorized,
            initial,
            host_key,
            known_hosts,
            initial_trust,
        }
    }

    fn authorize_arguments<'a>(home: &'a TestHome, destination: &'a str) -> [&'a str; 6] {
        [
            "machine",
            "add",
            "--bidirectional",
            "--home",
            home.path.to_str().unwrap(),
            destination,
        ]
    }

    fn add_pair(local: &TestHome, remote: &TestHome) -> std::process::Output {
        local
            .command(&test_binaries().facade)
            .env(
                "FACADE_TEST_SSH_HOST_KEYS",
                local.folder().join("ssh-host-keys"),
            )
            .args(authorize_arguments(remote, "devbox"))
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn kept_key(home: &TestHome, by: &Keys, name: &str, id: &str) {
        let private = home.path.join("framework/ssh/id_ed25519");
        assert_eq!(
            fs::metadata(&private).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let key = fs::read_to_string(private.with_extension("pub")).unwrap();
        let key = key.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
        let text = fs::read_to_string(&by.authorized).unwrap();
        assert!(
            text.starts_with(&by.initial),
            "the previous authorization remains"
        );
        assert_eq!(
            text.lines()
                .filter(|line| line.starts_with(&key)
                    && line.ends_with(&format!("# facade:{name}:{id}")))
                .count(),
            1,
            "{text}"
        );
    }

    fn pair(local: &TestHome, remote: &TestHome) -> (String, String, Keys, Keys) {
        let local_keys = keys(local);
        let remote_keys = keys(remote);
        install_machine_ssh(
            &[("laptop", local), ("devbox", remote)],
            &test_binaries().facade,
        );
        let local_id = name_machine(local, "laptop");
        let remote_id = name_machine(remote, "devbox");
        (local_id, remote_id, local_keys, remote_keys)
    }

    #[test]
    fn bidirectional_add_proves_each_key_then_removes_only_the_paired_authorizations() {
        let local = TestHome::new("key-laptop");
        let remote = TestHome::new("key-devbox");
        let (local_id, remote_id, local_keys, remote_keys) = pair(&local, &remote);
        let result = add_pair(&local, &remote);
        assert_eq!(
            result.status.code(),
            Some(0),
            "{}\n{}",
            stdout(&result),
            stderr(&result)
        );
        let receipts = stdout(&result);
        let lines: Vec<_> = receipts.lines().collect();
        assert_eq!(lines.len(), 4, "{receipts}");
        assert!(
            lines[0].starts_with("Installed the Facade Framework SSH key on devbox. This allows "),
            "{receipts}"
        );
        assert!(
            lines[1]
                .starts_with("Installed devbox's Facade Framework SSH key on laptop. This allows "),
            "{receipts}"
        );
        assert!(
            lines[2].starts_with("Saved the forward connection to devbox ("),
            "{receipts}"
        );
        assert!(
            lines[3].starts_with("Saved the return connection from devbox to laptop (")
                && lines[3].ends_with("@192.0.2.1)."),
            "{receipts}"
        );
        let notes = stderr(&result);
        assert!(
            notes.contains(
                "Note: While connected, devbox and any machine with a route from it can control \
                 agents on this machine and start new ones, even with YOLO off."
            ),
            "{notes}"
        );
        assert!(!notes.contains("no saved connection back"), "{notes}");
        kept_key(&local, &remote_keys, "laptop", &local_id);
        kept_key(&remote, &local_keys, "devbox", &remote_id);
        let trust = fs::read_to_string(&remote_keys.known_hosts).unwrap();
        let new_trust = trust.strip_prefix(&remote_keys.initial_trust).unwrap();
        assert_eq!(new_trust.lines().count(), 1, "{trust}");
        let mut fields = new_trust.split_whitespace();
        assert_eq!(fields.next(), Some("192.0.2.1"));
        assert_eq!(
            fields.take(2).collect::<Vec<_>>(),
            local_keys
                .host_key
                .split_whitespace()
                .take(2)
                .collect::<Vec<_>>(),
        );
        assert!(
            ssh_attempts(&remote)
                .lines()
                .any(|attempt| attempt.starts_with("interactive "))
        );
        assert!(ssh_serves(&remote).lines().any(|entry| entry == "admin"));

        for (source, destination, name) in
            [(&local, &remote, "devbox"), (&remote, &local, "laptop")]
        {
            source.kill_home_processes();
            destination.kill_home_processes();
            let attempts = ssh_attempts(destination);
            let listed = source.run_facade(&["list", "--machine", name]);
            assert_eq!(listed.status.code(), Some(0), "{}", stderr(&listed));
            assert!(stderr(&listed).starts_with(&format!(
                "No running agents or connected guests on {name}.\n"
            )));
            assert!(
                ssh_attempts(destination).len() > attempts.len(),
                "the saved route is cold"
            );
        }

        let removed = local.run_facade(&["machine", "remove", "--bidirectional", "devbox"]);
        assert_eq!(
            removed.status.code(),
            Some(0),
            "{}\n{}",
            stdout(&removed),
            stderr(&removed)
        );
        assert_eq!(
            stdout(&removed),
            "Removed the saved connection to devbox.\nRemoved devbox's Facade Framework SSH key from laptop.\nRemoved the saved return connection from devbox to laptop.\n"
        );
        assert!(removed.stderr.is_empty(), "{}", stderr(&removed));
        assert_eq!(
            fs::read_to_string(local_keys.authorized).unwrap(),
            local_keys.initial
        );
        assert_eq!(
            fs::read_to_string(remote_keys.authorized).unwrap(),
            remote_keys.initial
        );
    }

    #[test]
    fn failed_return_proof_rolls_back_just_the_return_and_leaves_the_forward_saved() {
        let local = TestHome::new("return-fails-laptop");
        let remote = TestHome::new("return-fails-devbox");
        let (local_id, remote_id, local_keys, remote_keys) = pair(&local, &remote);
        fs::write(local.folder().join("ssh-proof-other-key"), []).unwrap();
        let result = add_pair(&local, &remote);
        assert_eq!(
            result.status.code(),
            Some(1),
            "{}\n{}",
            stdout(&result),
            stderr(&result)
        );
        assert!(stdout(&result).contains("Saved the forward connection to devbox ("));
        assert!(
            stderr(&result).contains("Could not connect from devbox back to "),
            "{}",
            stderr(&result)
        );
        kept_key(&local, &remote_keys, "laptop", &local_id);
        assert_eq!(
            fs::read_to_string(&local_keys.authorized).unwrap(),
            local_keys.initial
        );
        let trust = fs::read_to_string(&remote_keys.known_hosts).unwrap();
        assert!(
            trust
                .strip_prefix(&remote_keys.initial_trust)
                .is_some_and(|remaining| remaining.trim().is_empty()),
            "return rollback must preserve the native trust file: {trust}",
        );
        let machine = machine_json(&local, &local_id).unwrap();
        assert_eq!(saved_ssh(&machine, &local_id, &remote_id)["kind"], "saved");

        let result = local.run_facade(&["machine", "remove", "devbox"]);
        assert_eq!(result.status.code(), Some(0), "{}", stderr(&result));
        assert_eq!(
            stdout(&result),
            "Removed the Facade Framework SSH key from devbox.\nRemoved the saved connection to devbox.\n"
        );
        assert_eq!(
            fs::read_to_string(&remote_keys.authorized).unwrap(),
            remote_keys.initial
        );
    }

    /// SEC-36, SEC-37: a remove without a scope, as a protocol client can send it, revokes the
    /// removed machine's key here. A `remove --bidirectional` from the
    /// other end afterwards still succeeds: it says that the machine refusing its key could not be
    /// checked, and cleans its own end without logging in again.
    #[test]
    fn a_remove_at_the_daemon_boundary_revokes_the_removed_machine_s_key() {
        let local = TestHome::new("no-return-laptop");
        let remote = TestHome::new("no-return-devbox");
        let (local_id, _, local_keys, remote_keys) = pair(&local, &remote);
        let added = add_pair(&local, &remote);
        assert_eq!(added.status.code(), Some(0), "{}", stderr(&added));
        kept_key(&local, &remote_keys, "laptop", &local_id);

        let removed = connect(&remote).call_ok(
            "machine.remove",
            json!({ "machine": local_id, "expected_machine_id": local_id }),
        );
        assert!(removed["transport"].is_object(), "{removed}");
        assert_eq!(
            fs::read_to_string(&remote_keys.authorized).unwrap(),
            remote_keys.initial,
            "the daemon revoked laptop's key on devbox"
        );

        let removed = local.run_facade(&["machine", "remove", "--bidirectional", "devbox"]);
        assert_eq!(
            removed.status.code(),
            Some(0),
            "{}\n{}",
            stdout(&removed),
            stderr(&removed)
        );
        assert_eq!(
            stdout(&removed),
            "Removed the saved connection to devbox.\nRemoved devbox's Facade Framework SSH key \
             from laptop.\ndevbox no longer accepts this machine's \
             Facade Framework SSH key. Its connection and authorization settings could not be \
             checked.\nThe local connection and SSH authorization have been removed.\n"
        );
        assert!(!stderr(&removed).contains("Error:"), "{}", stderr(&removed));
        assert_eq!(
            fs::read_to_string(&local_keys.authorized).unwrap(),
            local_keys.initial,
            "devbox's key on laptop went with its saved connection"
        );
        assert_eq!(
            fs::read_to_string(&remote_keys.authorized).unwrap(),
            remote_keys.initial
        );
    }

    /// SEC-36, DAPI-38: a revocation error preserves the completed route result and the ID
    /// the local Shell needs to retry.
    #[test]
    fn remove_reports_a_failed_revocation_with_the_completed_route() {
        let local = TestHome::new("revoke-source");
        let remote = TestHome::new("revoke-receiver");
        let (local_id, _, _, remote_keys) = pair(&local, &remote);
        let added = add_pair(&local, &remote);
        assert_eq!(added.status.code(), Some(0), "{}", stderr(&added));
        kept_key(&local, &remote_keys, "laptop", &local_id);
        let original = fs::read(&remote_keys.authorized).unwrap();
        let lock = remote_keys.authorized.with_extension("facade-lock");
        fs::remove_file(&lock).unwrap();
        fs::create_dir(&lock).unwrap();

        for (kind, had_route) in [("ide", true), ("terminal", false)] {
            let mut wire = DaemonTestClient::open(&remote);
            let welcome = wire.request(
                "hello",
                json!({ "api_versions": DAEMON_API_VERSIONS, "build": "test", "kind": kind }),
            );
            assert_eq!(welcome["result"]["api_version"], 1, "{welcome}");
            let reply = wire.call("machine.remove", json!({ "machine": local_id }));
            assert_eq!(error_reason(&reply), "unavailable", "{reply}");
            assert_eq!(
                reply["error"]["message"],
                "Could not revoke SSH authorization for laptop on this machine"
            );
            let receipt = &reply["error"]["data"]["details"]["removed"];
            assert_eq!(receipt["machine_id"], local_id, "{receipt}");
            assert_eq!(receipt.get("transport").is_some(), had_route, "{receipt}");
            assert_eq!(fs::read(&remote_keys.authorized).unwrap(), original);
        }

        let retry = remote.run_facade(&["machine", "remove", "--bidirectional", &local_id]);
        assert_eq!(retry.status.code(), Some(1), "{}", stderr(&retry));
        assert!(
            stderr(&retry).starts_with("Error: Could not revoke SSH authorization for laptop on "),
            "{}",
            stderr(&retry)
        );
        assert_eq!(fs::read(&remote_keys.authorized).unwrap(), original);
        fs::remove_dir(&lock).unwrap();
        let retry = remote.run_facade(&["machine", "remove", "--bidirectional", &local_id]);
        assert_eq!(retry.status.code(), Some(0), "{}", stderr(&retry));
        assert_eq!(
            stdout(&retry),
            "No saved connection to laptop was found.\n\
             Removed laptop's Facade Framework SSH key from devbox.\n"
        );
        assert_eq!(
            fs::read_to_string(&remote_keys.authorized).unwrap(),
            remote_keys.initial
        );
    }

    /// SEC-36: a machine that added this one with a password keeps no key here once it is
    /// removed, though this machine never saved a connection to it.
    fn add_one_way(local: &TestHome, remote: &TestHome) {
        let added = local
            .command(&test_binaries().facade)
            .env(
                "FACADE_TEST_SSH_HOST_KEYS",
                local.folder().join("ssh-host-keys"),
            )
            .args([
                "machine",
                "add",
                "--home",
                remote.path.to_str().unwrap(),
                "devbox",
            ])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(added.status.code(), Some(0), "{}", stderr(&added));
    }

    /// SEC-36: with no saved connection a plain remove changes no key file, and the command it
    /// names revokes the other machine's access.
    #[test]
    fn sec_36_a_plain_remove_without_a_saved_connection_leaves_the_keys_and_names_the_command() {
        let local = TestHome::new("one-way-laptop");
        let remote = TestHome::new("one-way-devbox");
        let (local_id, _, _, remote_keys) = pair(&local, &remote);
        add_one_way(&local, &remote);
        kept_key(&local, &remote_keys, "laptop", &local_id);

        let removed = remote.run_facade(&["machine", "remove", "laptop"]);
        assert_eq!(removed.status.code(), Some(0), "{}", stderr(&removed));
        assert_eq!(
            stdout(&removed),
            "No saved connection to laptop was found.\n  Tip: To revoke laptop's access to this \
             machine, run 'facade machine remove --bidirectional laptop'.\n"
        );
        kept_key(&local, &remote_keys, "laptop", &local_id);

        let revoked = remote.run_facade(&["machine", "remove", "--bidirectional", "laptop"]);
        assert_eq!(revoked.status.code(), Some(0), "{}", stderr(&revoked));
        assert_eq!(
            stdout(&revoked),
            "No saved connection to laptop was found.\nRemoved laptop's Facade Framework SSH key \
             from devbox.\n"
        );
        assert!(revoked.stderr.is_empty(), "{}", stderr(&revoked));
        assert_eq!(
            fs::read_to_string(&remote_keys.authorized).unwrap(),
            remote_keys.initial
        );
    }

    /// SEC-36, SEC-37: a machine known here that is no longer listed is still removed by its name,
    /// by the daemon that both removals ask.
    #[test]
    fn sec_37_a_known_machine_that_is_no_longer_listed_is_removed_by_its_name() {
        let local = TestHome::new("gone-laptop");
        let remote = TestHome::new("gone-devbox");
        let (local_id, _, _, remote_keys) = pair(&local, &remote);
        add_one_way(&local, &remote);
        // The connection ends with nothing asked of devbox, which keeps laptop's key.
        let mut wire = DaemonTestClient::open(&local);
        wire.request(
            "hello",
            json!({ "api_versions": DAEMON_API_VERSIONS, "build": "test", "kind": "ide" }),
        );
        let reply = wire.call(
            "machine.remove",
            json!({ "machine": "devbox", "keep_authorization": true }),
        );
        assert!(reply.get("error").is_none(), "{reply}");
        assert!(wait_until(secs(30), || {
            !stdout(&remote.run_facade(&["machine", "list"])).contains("laptop")
        }));
        kept_key(&local, &remote_keys, "laptop", &local_id);

        let removed = remote.run_facade(&["machine", "remove", "laptop"]);
        assert_eq!(removed.status.code(), Some(0), "{}", stderr(&removed));
        assert_eq!(
            stdout(&removed),
            "No saved connection to laptop was found.\n  Tip: To revoke laptop's access to this \
             machine, run 'facade machine remove --bidirectional laptop'.\n"
        );
        let revoked = remote.run_facade(&["machine", "remove", "--bidirectional", "laptop"]);
        assert_eq!(revoked.status.code(), Some(0), "{}", stderr(&revoked));
        assert_eq!(
            stdout(&revoked),
            "No saved connection to laptop was found.\nRemoved laptop's Facade Framework SSH key \
             from devbox.\n"
        );
        assert_eq!(
            fs::read_to_string(&remote_keys.authorized).unwrap(),
            remote_keys.initial
        );
    }

    /// SEC-36: a plain remove takes this machine's key back from the other machine, and says so
    /// only where it did.
    #[test]
    fn sec_36_a_plain_remove_takes_this_machine_s_key_back_and_says_what_it_did() {
        let local = TestHome::new("key-note-laptop");
        let remote = TestHome::new("key-note-devbox");
        let (local_id, _, local_keys, remote_keys) = pair(&local, &remote);
        add_one_way(&local, &remote);
        kept_key(&local, &remote_keys, "laptop", &local_id);
        let removed = local.run_facade(&["machine", "remove", "devbox"]);
        assert_eq!(removed.status.code(), Some(0), "{}", stderr(&removed));
        assert_eq!(
            stdout(&removed),
            "Removed the Facade Framework SSH key from devbox.\nRemoved the saved connection to \
             devbox.\n"
        );
        assert!(removed.stderr.is_empty(), "{}", stderr(&removed));
        assert_eq!(
            fs::read_to_string(&remote_keys.authorized).unwrap(),
            remote_keys.initial
        );
        assert_eq!(
            fs::read_to_string(&local_keys.authorized).unwrap(),
            local_keys.initial
        );

        // The key line there without Facade Framework's mark is not its own to remove.
        add_one_way(&local, &remote);
        let marked = fs::read_to_string(&remote_keys.authorized).unwrap();
        let unmarked = marked.replace(&format!(" # facade:laptop:{local_id}"), "");
        assert_ne!(unmarked, marked);
        fs::write(&remote_keys.authorized, &unmarked).unwrap();
        let removed = local.run_facade(&["machine", "remove", "devbox"]);
        assert_eq!(removed.status.code(), Some(0), "{}", stderr(&removed));
        assert_eq!(
            stdout(&removed),
            "No Facade Framework SSH key from this machine was found on devbox.\nRemoved the saved \
             connection to devbox.\n"
        );
        assert_eq!(
            fs::read_to_string(&remote_keys.authorized).unwrap(),
            unmarked
        );

        // A machine that cannot be reached keeps the key; the saved connection still goes.
        fs::write(&remote_keys.authorized, &remote_keys.initial).unwrap();
        add_one_way(&local, &remote);
        fs::write(remote.folder().join("ssh-offline"), []).unwrap();
        let removed = local.run_facade(&["machine", "remove", "devbox"]);
        assert_eq!(removed.status.code(), Some(1), "{}", stderr(&removed));
        assert_eq!(
            stdout(&removed),
            "Removed the saved connection to devbox.\n"
        );
        let warning = stderr(&removed);
        assert!(
            warning.starts_with(
                "Warning: Could not remove the Facade Framework SSH key from devbox: "
            ),
            "{warning}"
        );
        assert!(
            warning.contains("devbox may still accept it.\n  Tip: When devbox is reachable, run 'facade machine add --home "),
            "{warning}"
        );
        assert!(
            warning.ends_with("devbox' and then 'facade machine remove devbox'.\n"),
            "{warning}"
        );
        kept_key(&local, &remote_keys, "laptop", &local_id);
    }

    /// A client as Facade Extension is one, whose removals the Shell has no part in.
    fn editor(home: &TestHome) -> DaemonTestClient {
        let mut wire = DaemonTestClient::open(home);
        let welcome = wire.request(
            "hello",
            json!({ "api_versions": DAEMON_API_VERSIONS, "build": "test", "kind": "ide" }),
        );
        assert_eq!(welcome["result"]["api_version"], 1, "{welcome}");
        wire
    }

    fn saved_connection(home: &TestHome, id: &str) -> bool {
        let local = connect(home).call_ok("machine.list", json!({}));
        let rows = local["machines"].as_array().unwrap();
        rows.iter().any(|row| {
            row["connections"].as_array().is_some_and(|connections| {
                connections
                    .iter()
                    .any(|saved| saved["kind"] == "saved" && saved["machine_id"] == id)
            })
        })
    }

    /// SEC-36, SEC-37, DAPI-38: with a scope the daemon takes the other machine's side too, and its
    /// result says what became of each side.
    #[test]
    fn sec_37_a_removal_with_a_scope_takes_each_side_and_says_what_became_of_it() {
        let local = TestHome::new("scope-laptop");
        let remote = TestHome::new("scope-devbox");
        let (local_id, remote_id, local_keys, remote_keys) = pair(&local, &remote);
        let added = add_pair(&local, &remote);
        assert_eq!(added.status.code(), Some(0), "{}", stderr(&added));
        let devbox_key_here = fs::read_to_string(&local_keys.authorized).unwrap();
        assert_ne!(devbox_key_here, local_keys.initial);

        let refused = editor(&local).call(
            "machine.remove",
            json!({ "machine": remote_id, "scope": "plain", "keep_authorization": true }),
        );
        assert_eq!(error_reason(&refused), "invalid_argument", "{refused}");

        let removed = editor(&local).call_ok(
            "machine.remove",
            json!({ "machine": remote_id, "scope": "plain" }),
        );
        assert_eq!(
            removed["there"],
            json!({ "status": "answered", "key": { "status": "removed" } }),
            "{removed}"
        );
        assert!(removed.get("authorization").is_none(), "{removed}");
        assert!(removed["transport"].is_object(), "{removed}");
        assert!(!saved_connection(&local, &remote_id));
        assert_eq!(
            fs::read_to_string(&remote_keys.authorized).unwrap(),
            remote_keys.initial,
            "laptop's key went from devbox"
        );
        assert_eq!(
            fs::read_to_string(&local_keys.authorized).unwrap(),
            devbox_key_here,
            "a plain removal leaves devbox's key here"
        );

        let added = add_pair(&local, &remote);
        assert_eq!(added.status.code(), Some(0), "{}", stderr(&added));
        let removed = editor(&local).call_ok(
            "machine.remove",
            json!({ "machine": remote_id, "scope": "bidirectional" }),
        );
        assert_eq!(
            removed["there"],
            json!({
                "status": "answered",
                "key": { "status": "removed" },
                "return_connection": { "status": "removed" },
            }),
            "{removed}"
        );
        assert_eq!(
            removed["authorization"],
            json!({ "status": "removed" }),
            "{removed}"
        );
        assert!(!saved_connection(&local, &remote_id));
        assert!(!saved_connection(&remote, &local_id));
        assert_eq!(
            fs::read_to_string(&local_keys.authorized).unwrap(),
            local_keys.initial
        );
        assert_eq!(
            fs::read_to_string(&remote_keys.authorized).unwrap(),
            remote_keys.initial
        );

        // A machine that cannot be reached: the connection goes, and the reason is given.
        add_one_way(&local, &remote);
        fs::write(remote.folder().join("ssh-offline"), []).unwrap();
        let removed = editor(&local).call_ok(
            "machine.remove",
            json!({ "machine": remote_id, "scope": "plain" }),
        );
        assert_eq!(removed["there"]["status"], "unconfirmed", "{removed}");
        assert!(
            removed["there"]["reason"]
                .as_str()
                .is_some_and(|reason| !reason.is_empty() && !reason.contains('\n')),
            "{removed}"
        );
        assert!(!saved_connection(&local, &remote_id));
        fs::remove_file(remote.folder().join("ssh-offline")).unwrap();

        // A machine that already removed this one's key refuses the login.
        fs::write(&remote_keys.authorized, &remote_keys.initial).unwrap();
        add_one_way(&local, &remote);
        fs::write(&remote_keys.authorized, &remote_keys.initial).unwrap();
        let removed = editor(&local).call_ok(
            "machine.remove",
            json!({ "machine": remote_id, "scope": "bidirectional" }),
        );
        assert_eq!(
            removed["there"],
            json!({ "status": "refused" }),
            "{removed}"
        );
        assert_eq!(
            removed["authorization"],
            json!({ "status": "absent" }),
            "{removed}"
        );
        assert!(!saved_connection(&local, &remote_id));
    }

    pub(super) fn take_one_machine_s_key_edit_and_nothing_else() {
        let local = TestHome::new("key-edit-laptop");
        let remote = TestHome::new("key-edit-devbox");
        let (_, _, local_keys, _) = pair(&local, &remote);
        let id = "8abd1e14-8b27-42c0-8eb6-6b687b7b9af0";
        let public = generate(&local, &local.folder().join("peer-key"));
        let key = public.split_whitespace().nth(1).unwrap();
        let edit =
            |words: &[&str]| local.run_facade(&[&["machine", "authorized-keys"], words].concat());
        for refused in [
            &["remove", "devbox"][..],
            &["remove", id, "more"],
            &["add", id, "Dev Box", key],
            &["add", id, "devbox", "not-a-key"],
            &["replace", id],
            &["add", id, "devbox", key, "--ask"],
        ] {
            let result = edit(refused);
            assert!(!result.status.success(), "{refused:?}");
            assert_eq!(
                fs::read_to_string(&local_keys.authorized).unwrap(),
                local_keys.initial,
                "{refused:?}"
            );
        }
        let added = edit(&["add", id, "devbox", key]);
        assert_eq!(added.status.code(), Some(0), "{}", stderr(&added));
        let text = fs::read_to_string(&local_keys.authorized).unwrap();
        assert_eq!(
            text,
            format!(
                "{}ssh-ed25519 {key} # facade:devbox:{id}\n",
                local_keys.initial
            )
        );
        let again = edit(&["add", id, "devbox", key]);
        assert_eq!(again.status.code(), Some(3), "{}", stderr(&again));

        let removed = local.run_facade(&["machine", "remove", "--bidirectional", id]);
        assert_eq!(removed.status.code(), Some(0), "{}", stderr(&removed));
        assert_eq!(
            stdout(&removed),
            format!(
                "No saved connection to {id} was found.\nRemoved {id}'s Facade Framework SSH key \
                 from laptop.\n"
            )
        );
        assert_eq!(
            fs::read_to_string(&local_keys.authorized).unwrap(),
            local_keys.initial
        );
        let nothing = edit(&["remove", id]);
        assert_eq!(nothing.status.code(), Some(3), "{}", stderr(&nothing));
        // A file this account can write needs no permission, with `--ask` too.
        let asked = edit(&["remove", id, "--ask"]);
        assert_eq!(asked.status.code(), Some(3), "{}", stderr(&asked));
    }

    #[test]
    fn bidirectional_remove_confirms_peer_identity_before_revoking_remote_authorization() {
        let local = TestHome::new("remove-laptop");
        let remote = TestHome::new("remove-devbox");
        let (local_id, remote_id, local_keys, remote_keys) = pair(&local, &remote);
        let result = add_pair(&local, &remote);
        assert_eq!(
            result.status.code(),
            Some(0),
            "{}\n{}",
            stdout(&result),
            stderr(&result)
        );
        let remote_authorization = fs::read_to_string(&remote_keys.authorized).unwrap();

        remote.kill_home_processes();
        let wrong_id = "8abd1e14-8b27-42c0-8eb6-6b687b7b9af0";
        assert_ne!(wrong_id, remote_id);
        rusqlite::Connection::open(remote.path.join("framework/facade.db"))
            .unwrap()
            .execute("UPDATE machine SET machine_id = ?1", [wrong_id])
            .unwrap();
        let result = local.run_facade(&["machine", "remove", "--bidirectional", "devbox"]);
        assert_eq!(
            result.status.code(),
            Some(1),
            "{}\n{}",
            stdout(&result),
            stderr(&result)
        );
        assert_eq!(
            stdout(&result),
            "Removed the saved connection to devbox.\nRemoved devbox's Facade Framework SSH key from laptop.\n"
        );
        let error = stderr(&result);
        assert!(
            error.starts_with("Warning: Could not confirm removal on devbox: "),
            "{error}"
        );
        assert_eq!(
            error.lines().skip(1).collect::<Vec<_>>(),
            [
                "  Tip: Please check the return connection and SSH authorization on devbox."
                    .to_owned(),
                format!(
                    "On devbox, run 'facade machine list' and find the saved return connection to laptop (machine ID {local_id}). If it is still listed, run 'facade machine remove <MACHINE>' with the ID shown in that row."
                ),
            ],
        );
        assert_eq!(
            fs::read_to_string(local_keys.authorized).unwrap(),
            local_keys.initial
        );
        assert_eq!(
            fs::read_to_string(remote_keys.authorized).unwrap(),
            remote_authorization
        );
    }
}

/// Both interfaces list the newest agents first and provide the same usable addresses.
#[test]
fn agent_lists_are_newest_first_across_machines() {
    let first = TestHome::new("list-first");
    let second = TestHome::new("list-second");
    install_machine_ssh(
        &[("first", &first), ("second", &second)],
        &test_binaries().facade,
    );
    name_machine(&first, "first");
    let second_id = name_machine(&second, "second");

    let caller = first.start_named_fake("caller", &[]);
    first.start_named_fake("local-2", &[]);
    second.start_named_fake("remote", &[]);
    for number in 3..=10 {
        first.start_named_fake(&format!("local-{number}"), &[]);
    }
    let _link = MachineLink::open(&first, "second", &second);
    wait_for_route(&first, &second_id, &[&second_id]);

    let expected = [
        "a10@first",
        "a9@first",
        "a8@first",
        "a7@first",
        "a6@first",
        "a5@first",
        "a4@first",
        "a3@first",
        "a1@second",
        "a2@first",
        "a1@first",
    ];
    let table = first.list_table();
    assert_eq!(table.column("Reference"), expected);
    let listed = first.agent_list();
    let mut agents = listed["agents"].as_array().unwrap().clone();
    let ids: Vec<_> = agents
        .iter()
        .map(|agent| agent["address"].as_str().unwrap())
        .collect();
    assert_eq!(ids, expected);
    assert!(agents.windows(2).all(|pair| {
        pair[0]["started_at"].as_str().unwrap() >= pair[1]["started_at"].as_str().unwrap()
    }));
    assert!(agents.iter().all(|agent| agent["type"] == "managed"
        && agent.get("id").is_none()
        && agent.get("agent_id").is_none()
        && agent.get("label").is_none()));

    for agent in &mut agents {
        let agent = agent.as_object_mut().unwrap();
        agent.shift_remove("reference");
        let address = agent.shift_remove("address").unwrap();
        agent.insert("id".into(), address);
    }
    let mut mcp = McpTestClient::open(&first, &caller.id);
    let response = mcp.call("list_agents", json!({}));
    assert_eq!(response["status"], "success", "{response}");
    let machines = response["data"]["machines"].as_array().unwrap();
    assert_eq!(machines.len(), 2, "{response}");
    for machine in machines {
        assert_eq!(machine["state"], "online", "{machine}");
        assert_eq!(machine["status"], "answered", "{machine}");
        assert!(machine.get("answered_at").is_none(), "{machine}");
        assert!(machine.get("responded_at").is_none(), "{machine}");
        assert!(machine.get("unreachable").is_none(), "{machine}");
    }
    let rows = response["data"]["agents"]
        .as_array()
        .expect("listed agents");
    assert_eq!(rows, &agents);

    let target = &rows[8]["id"];
    assert_eq!(target, "a1@second");
    let screen = mcp.call("read_screen", json!({ "agent": target }));
    assert_eq!(screen["status"], "success", "{screen}");

    name_machine(&second, "first");
    assert!(wait_until(secs(10), || machine_json(&first, &second_id)
        .is_some_and(|row| row["name"] == "first")));
    let duplicate = mcp.call("list_agents", json!({}));
    let target = &duplicate["data"]["agents"][8]["id"];
    let selector = target.as_str().unwrap().strip_prefix("a1@").unwrap();
    assert!(
        selector.len() >= 8 && second_id.replace('-', "").starts_with(selector),
        "{duplicate}"
    );
    let screen = mcp.call("read_screen", json!({ "agent": target }));
    assert_eq!(screen["status"], "success", "{screen}");
}

/// A temporary link is symmetric. The agent stays on its running machine through a disconnected
/// attach, and its terminal can be operated again once the screen is refreshed.
#[test]
fn two_machines_start_message_attach_and_stop_the_same_agent() {
    let first = TestHome::new("machine-first");
    let second = TestHome::new("machine-second");
    let programs = test_binaries();
    install_machine_ssh(&[("first", &first), ("second", &second)], &programs.facade);
    let first_id = name_machine(&first, "first");
    let second_id = name_machine(&second, "second");
    let link = MachineLink::open(&first, "second", &second);
    wait_for_route(&first, &second_id, &[&second_id]);
    wait_for_route(&second, &first_id, &[&first_id]);

    let listed = first.run_facade_ok(&["machine", "list"]);
    let remote_row = listed
        .lines()
        .find(|line| line.split_whitespace().next() == Some("second"))
        .expect("the remote machine has a row");
    let selector = remote_row.split_whitespace().nth(1).expect("the ID column");
    assert_eq!(selector, &second_id.replace('-', "")[..8], "{listed}");
    let sender = first.start_named_fake("caller", &[]);
    let project = facade_base::files::real_path(&second.project).unwrap();
    let project = project.to_str().unwrap();
    let started = first.run_facade_ok(&[
        "start",
        "-d",
        "--machine",
        selector,
        "--workdir",
        project,
        "--name",
        "worker",
        "fake",
    ]);
    let worker = second.agent_from_watch("worker").expect("the remote run");
    let id = worker["reference"]["agent_id"].as_str().unwrap();
    // The command line names an agent of another machine with its machine: a1@second.
    let address = started_ref(&started);
    assert_eq!(address, format!("{id}@second"));
    assert_eq!(
        started,
        format!("Started worker ({address}) in the background.\n")
    );
    let target = format!("{id}@{}", second_id.replace('-', ""));
    let from = format!("{}@first", sender.id);
    assert_eq!(worker["cwd"], project, "{worker}");
    assert_eq!(worker["reference"]["machine_id"], second_id, "{worker}");
    let remote = connect(&first).call("agent.inspect", json!({ "target": target }));
    assert_eq!(remote["result"]["agent"]["pid"], worker["pid"], "{remote}");
    // Each machine has an a1 and reaches the other: the address names the worker alone.
    assert!(wait_for_screen_text(&second, &target, "❯"));

    let invalid_budget = connect(&first).call(
        "agent.send",
        json!({ "to": target, "text": "bad budget", "time_left_ms": "1000" }),
    );
    assert_eq!(
        error_reason(&invalid_budget),
        "invalid_argument",
        "{invalid_budget}"
    );
    assert!(
        invalid_budget["error"]["message"]
            .as_str()
            .unwrap()
            .contains("expected u64")
    );
    let mut caller = McpTestClient::open_configured(&first, &sender.id);
    let mut receiver = McpTestClient::open_configured(&second, id);
    let sent = caller.call(
        "send_message",
        json!({ "to": target, "text": "request across machines" }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    assert_eq!(sent["data"]["id"], "m1@second", "{sent}");
    assert!(wait_for_screen_text(
        &second,
        &target,
        "request across machines"
    ));
    second.wait_for_terminal_delivery(1);
    let inbox = receiver.call("read_messages", json!({ "last": 1 }));
    assert_eq!(inbox["status"], "success", "{inbox}");
    let received = &inbox["data"]["messages"][0];
    assert_eq!(received["id"], "m1", "{inbox}");
    assert_eq!(received["from"], from);
    let reply = receiver.call(
        "send_message",
        json!({
            "to": received["from"], "text": "reply across machines", "reply_to": received["id"],
        }),
    );
    assert_eq!(reply["status"], "success", "{reply}");
    let reply_id = reply["data"]["id"].as_str().unwrap();
    assert_eq!(reply_id, "m1@first", "{reply}");
    assert!(wait_for_screen_text(
        &first,
        &sender.address,
        "reply across machines"
    ));
    let expected = format!(
        "📨 Message m1 from worker ({id}@second) · in reply to m1@second\nreply across machines "
    );
    first.wait_for_terminal_delivery(1);
    assert_eq!(first.submitted_messages(), [expected]);
    let read = caller.call("read_messages", json!({ "last": 1 }));
    assert_eq!(read["status"], "success", "{read}");
    let message = &read["data"]["messages"][0];
    assert_eq!(message["from"], format!("{id}@second"), "{read}");
    assert_eq!(message["reply_to"], "m1@second", "{read}");
    assert_eq!(message["id"], "m1", "{read}");
    assert_eq!(message["text"], "reply across machines", "{read}");
    let sent = caller.call(
        "send_message",
        json!({
            "to": message["from"], "reply_to": message["id"], "text": "copied both addresses",
        }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    assert_eq!(sent["data"]["id"], "m2@second", "{sent}");
    assert!(sent["data"].get("address").is_none(), "{sent}");
    assert!(wait_for_screen_text(
        &second,
        &target,
        "copied both addresses"
    ));
    second.wait_for_terminal_delivery(2);
    assert_eq!(
        second.submitted_messages(),
        [
            format!("📨 Message m1 from caller ({from})\nrequest across machines "),
            format!(
                "📨 Message m2 from caller ({from}) · in reply to m1@first\ncopied both addresses "
            ),
        ]
    );
    let after = caller.call("read_messages", json!({ "after": reply_id }));
    assert_eq!(after["status"], "success", "{after}");
    assert_eq!(after["data"]["messages"], json!([]), "{after}");
    let foreign = caller.call("read_messages", json!({ "after": sent["data"]["id"] }));
    assert_eq!(foreign["reason"], "invalid_argument", "{foreign}");

    // What the command line printed, and a name with its machine, name the same agent.
    for agent in [target.as_str(), address, "worker@second"] {
        assert!(
            first
                .run_facade_ok(&["screen", agent])
                .contains("request across machines"),
            "{agent}"
        );
    }
    first.run_facade_ok(&["type", &target, "typed from first", "--enter"]);
    assert!(wait_for_screen_text(&second, &target, "typed from first"));

    let mut terminal = TestTerminal::spawn(
        first
            .command(&programs.facade)
            .env("FACADE_TEST_GATES", "attach-evidence")
            .args(["attach", &target]),
        110,
        30,
    );
    assert!(
        terminal.wait_for(secs(10), |screen| screen.contains("typed from first")),
        "{}",
        terminal.text()
    );
    assert!(
        terminal.wait_for_output(secs(0), &format!("Attached to worker ({address}).")),
        "{}",
        terminal.text()
    );
    drop(link);
    let mut wire = connect(&first);
    assert!(
        wait_until(secs(15), || {
            let refused = wire.call("agent.screen", json!({ "target": target }));
            error_reason(&refused) == "unavailable"
        }),
        "the remote target is still reachable after dropping the link"
    );
    assert_eq!(terminal.output_count(ATTACH_RECONNECT_NOTE), 0);
    assert_eq!(second.agent_record(id).unwrap()["pid"], worker["pid"]);
    assert!(terminal.wait_exit(secs(0)).is_none(), "{}", terminal.text());
    first.wait_for_gate("attach-disconnected");
    let discarded = b"discard while disconnected";
    terminal.send(discarded);
    first.wait_for_gate("attach-buffered-input");
    second.run_facade_ok(&["type", id, "drawn while disconnected", "--enter"]);
    let _link = MachineLink::open(&first, "second", &second);
    assert!(
        terminal.wait_for(secs(15), |screen| screen
            .contains("drawn while disconnected")),
        "{}",
        terminal.text()
    );
    assert!(
        terminal.wait_for_output(
            secs(5),
            &format!(
                "Warning: {} bytes typed while disconnected were not sent.",
                discarded.len()
            )
        ) && terminal.output_count(&format!("Reconnected to worker ({address}).")) > 0
    );
    terminal.send(b"typed after refresh\r");
    assert!(wait_for_screen_text(
        &second,
        &target,
        "typed after refresh"
    ));
    assert!(
        !second
            .screen(&target)
            .contains("discard while disconnected")
    );
    terminal.send(b"\x1d");
    assert!(
        terminal
            .wait_exit(secs(10))
            .is_some_and(|exit| exit.success())
    );

    assert!(
        terminal.wait_for_output(secs(0), &format!("Detached from worker ({address}).")),
        "{}",
        terminal.text()
    );
    assert_eq!(
        first.run_facade_ok(&["stop", &target]),
        format!("Stopping worker ({address}).\n")
    );
    assert!(wait_until(LOADED_TIMEOUT, || second
        .agent_record(id)
        .is_some_and(|record| record["process"] == "ended")));
}

/// A remote start defaults to the peer's login folder. Only the execution machine interprets an
/// explicit folder, and an ambiguous selector still fails through the daemon.
#[test]
fn start_folder_uses_the_remote_login_folder_and_requires_absolute_paths() {
    let first = TestHome::new("folder-first");
    let second = TestHome::new("folder-peer");
    let programs = test_binaries();
    install_machine_ssh(&[("second", &second), ("first", &first)], &programs.facade);
    let first_id = name_machine(&first, "first");
    let second_id = name_machine(&second, "second");
    let _link = MachineLink::open(&first, "second", &second);
    wait_for_route(&first, &second_id, &[&second_id]);

    // A start runs a CLI the running machine's settings list: the test CLI by its rule there.
    let fake = "fake";
    first.run_facade_ok(&[
        "start",
        "-d",
        "--machine",
        "second",
        "--name",
        "login",
        fake,
    ]);
    let agent = second.agent_from_watch("login").unwrap();
    let started_folder = Path::new(agent["cwd"].as_str().unwrap());
    assert_eq!(
        real_path(started_folder).unwrap(),
        real_path(&second.user_home()).unwrap(),
        "{agent}"
    );
    assert_eq!(agent["reference"]["machine_id"], second_id, "{agent}");

    // The remote start reads PATH from the login shell, so its error says which file sets it.
    std::fs::write(
        second.path.join("facade.json"),
        r#"{"clis": {"gone": {"type": "fake", "program": "no-such-cli"}}}"#,
    )
    .unwrap();
    let missing = first.run_facade(&["start", "-d", "--machine", "second", "gone"]);
    let said = stderr(&missing);
    assert_eq!(missing.status.code(), Some(1), "{said}");
    #[cfg(unix)]
    assert!(
        said.contains(
            "Could not start \"gone\" on second. no-such-cli was not found on PATH. Facade \
             Framework reads PATH from "
        ) && said.contains(" as a login shell without a terminal"),
        "{said}"
    );
    std::fs::remove_file(second.path.join("facade.json")).unwrap();

    let refused = first.run_facade(&[
        "start",
        "-d",
        "--machine",
        "second",
        "--workdir",
        ".",
        "--name",
        "relative",
        fake,
    ]);
    // The invoking shell needs the selected machine to resolve this location.
    assert_eq!(refused.status.code(), Some(1), "{}", stderr(&refused));
    assert!(
        stderr(&refused).contains("absolute path") && stderr(&refused).contains("second"),
        "{}",
        stderr(&refused)
    );
    assert!(second.listed_agent("relative").is_none());

    first.run_facade_ok(&["machine", "rename", &first_id.replace('-', ""), "second"]);
    let ambiguous =
        first.run_facade(&["start", "-d", "--machine", "second", "--workdir", ".", fake]);
    assert_eq!(ambiguous.status.code(), Some(1), "{}", stderr(&ambiguous));
    assert!(
        stderr(&ambiguous).contains("More than one machine is named"),
        "{}",
        stderr(&ambiguous)
    );
}

#[test]
fn a_cross_machine_send_replays_its_original_settlement_after_reconnect() {
    let origin = TestHome::new("send-origin");
    let peer = TestHome::new("send-peer");
    install_machine_ssh(
        &[("origin", &origin), ("peer", &peer)],
        &test_binaries().facade,
    );
    peer.start_facade_with(&[("FACADE_TEST_GATES", "before-send-answer")]);
    name_machine(&origin, "origin");
    let peer_id = name_machine(&peer, "peer");
    let worker = peer.start_named_fake("worker", &[]);
    let link = MachineLink::open(&origin, "peer", &peer);
    wait_for_route(&origin, &peer_id, &[&peer_id]);
    let text = "one cross-machine submission";
    let args = json!({ "to": "worker", "text": text, "request_id": "across-reconnect" });
    let mut sending = connect(&origin);
    let id = sending.send("call", json!({ "op": "agent.send", "args": args }));
    peer.wait_for_gate("before-send-answer");
    assert!(wait_until(secs(5), || peer
        .submitted_messages()
        .iter()
        .any(|message| message.contains(text))));
    drop(link);
    let first = sending
        .wait_for_response(id, LOADED_TIMEOUT)
        .expect("the cut link settles the call");
    assert_eq!(
        first["error"]["data"]["details"]["execution"], "outcome_unknown",
        "{first}"
    );
    drop(sending);
    peer.release_gate("before-send-answer");
    peer.remove_agent(&worker.id);

    let replacement = origin.start_named_fake("worker", &[]);
    assert_eq!(
        replacement.id, worker.id,
        "machine-local numbers can coincide"
    );
    let daemon = origin.kill_daemon();
    origin
        .wait_for_daemon_after(daemon, LOADED_TIMEOUT)
        .expect("the origin restarted");
    let mut reconnected = connect(&origin);
    let offline = reconnected.call("agent.send", args.clone());
    assert_eq!(
        offline["error"]["data"]["details"]["execution"], "outcome_unknown",
        "{offline}"
    );
    assert!(
        origin.submitted_messages().is_empty(),
        "nothing went to the replacement"
    );

    let _link = MachineLink::open(&origin, "peer", &peer);
    wait_for_route(&origin, &peer_id, &[&peer_id]);
    let replay = reconnected.call("agent.send", args);
    assert_eq!(replay["result"]["id"], "m1@peer", "{replay}");
    assert_eq!(replay["result"]["repeated"], true, "{replay}");
    assert_eq!(replay["result"]["message"]["to"], worker.id, "{replay}");
    assert_eq!(
        replay["result"]["message"]["delivery"]["status"], "success",
        "{replay}"
    );
    assert!(
        origin.submitted_messages().is_empty(),
        "the replacement did not receive the replay"
    );
    assert_eq!(
        peer.submitted_messages()
            .iter()
            .filter(|message| message.contains(text))
            .count(),
        1
    );
}

/// DAPI-26, SHELL-17: a forwarded send spends the holder's admission wait, and the source
/// still receives the held-draft result before its Shell deadline.
#[test]
fn a_forwarded_send_uses_its_budget_while_waiting_for_admission() {
    let origin = TestHome::new("send-admission-origin");
    let peer = TestHome::new("send-admission-peer");
    let gate = "before-send-admission";
    peer.start_facade_with(&[("FACADE_TEST_GATES", gate)]);
    name_machine(&origin, "origin");
    let peer_id = name_machine(&peer, "peer");
    let worker = peer.start_named_fake("worker", &[]);
    peer.run_facade_ok(&["type", &worker.address, "my draft"]);
    assert!(wait_for_screen_text(&peer, &worker.address, "❯ my draft"));

    let _link = ObservedMachineLink::open(&origin, &peer);
    wait_for_route(&origin, &peer_id, &[&peer_id]);
    let mut sending = origin
        .command(&test_binaries().facade)
        .args(["send", "-w", "-t", "10", &worker.address, "hello"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("could not run facade send");
    peer.wait_for_gate(gate);
    std::thread::sleep(Duration::from_millis(1_250));
    peer.release_gate(gate);

    if !wait_until(LOADED_TIMEOUT, || sending.try_wait().unwrap().is_some()) {
        sending.kill().unwrap();
        panic!("the Shell did not answer");
    }
    let sent = sending.wait_with_output().unwrap();
    let said = stderr(&sent);
    assert_eq!(sent.status.code(), Some(1), "{said}");
    assert!(
        said.contains("Its terminal has an unfinished draft."),
        "{said}"
    );
    assert!(peer.submitted_messages().is_empty());
}

/// A peer cancel withdraws a forwarded send held behind a draft. The originating client
/// recovers the receiver's settlement by retrying with the original request ID.
#[test]
fn an_idless_peer_cancel_withdraws_a_pending_forwarded_send() {
    let origin = TestHome::new("cancel-origin");
    let peer = TestHome::new("cancel-peer");
    let origin_id = name_machine(&origin, "origin");
    let peer_id = name_machine(&peer, "peer");
    let keys = peer.project.join("worker-keys");
    let worker = peer.start_named_fake("worker", &[("FAKECLI_KEYS", keys.to_str().unwrap())]);
    let target = json!({ "machine_id": peer_id, "agent_id": worker.id });
    type_raw(
        &mut connect(&peer),
        &worker.address,
        "hold the forwarded message",
    );
    assert!(wait_for_screen_text(
        &peer,
        &worker.address,
        "❯ hold the forwarded message"
    ));
    let before = std::fs::read(&keys).unwrap();
    assert!(!before.is_empty(), "the draft reached the recipient");
    let bridge = ObservedMachineLink::open(&origin, &peer);
    wait_for_route(&origin, &peer_id, &[&peer_id]);

    let mut sender = connect(&origin);
    let text = "withdraw this forwarded message";
    let args =
        json!({ "to": target, "text": text, "request_id": "peer-cancel", "wait_for": "delivery" });
    let send_id = sender.send("call", json!({ "op": "agent.send", "args": args }));
    let sent = observed_frame(&bridge.from_front, "the pending forwarded send", |frame| {
        frame["method"] == "forward" && frame["params"]["params"]["op"] == "agent.send"
    });
    assert_eq!(sent["params"]["route"], json!([peer_id]), "{sent}");
    assert_eq!(
        sent["params"]["caller"],
        json!({ "kind": "terminal", "machine_id": origin_id }),
        "{sent}"
    );
    assert_eq!(sent["params"]["params"]["args"], args, "{sent}");
    let peer_request = sent["id"].as_u64().expect("the peer request ID");
    let admitted = format!("sent m1 to #{}, request peer-cancel", worker.id);
    assert!(wait_until(secs(10), || peer
        .daemon_log()
        .contains(&admitted)));
    assert_eq!(std::fs::read(&keys).unwrap(), before);

    let acknowledgement = sender.request("cancel", json!({ "id": send_id }));
    assert_eq!(acknowledgement["result"], json!({}), "{acknowledgement}");
    let cancel = observed_frame(&bridge.from_front, "the peer cancellation", |frame| {
        frame["method"] == "cancel"
    });
    assert_eq!(
        cancel,
        json!({ "jsonrpc": "2.0", "method": "cancel", "params": { "id": peer_request } })
    );
    let original = sender
        .wait_for_response(send_id, LOADED_TIMEOUT)
        .expect("the cancelled originating request settles");
    assert_eq!(original["id"], send_id, "{original}");
    assert_eq!(error_reason(&original), "unavailable", "{original}");
    assert_eq!(
        original["error"]["data"]["details"]["execution"], "outcome_unknown",
        "{original}"
    );
    assert_eq!(std::fs::read(&keys).unwrap(), before);
    assert!(peer.submitted_messages().is_empty());

    let replay = sender.call("agent.send", args);
    assert_eq!(error_reason(&replay), "cancelled", "{replay}");
    assert!(
        replay["error"]["message"]
            .as_str()
            .unwrap()
            .contains("m1 was withdrawn"),
        "{replay}"
    );
    let retried = observed_frame(
        &bridge.from_front,
        "the replay of the forwarded send",
        |frame| frame["method"] == "forward" && frame["params"]["params"]["op"] == "agent.send",
    );
    assert_ne!(retried["id"], peer_request, "{retried}");
    let result = observed_frame(&bridge.from_peer, "the peer's replay settlement", |frame| {
        if frame.get("method").is_none() {
            assert!(
                frame["id"].is_u64() && frame["id"] != peer_request,
                "unexpected cancel response: {frame}"
            );
        }
        frame["id"] == retried["id"]
    });
    assert_eq!(error_reason(&result), "cancelled", "{result}");
    assert_eq!(std::fs::read(&keys).unwrap(), before);

    peer.erase_typed(&worker.address, "hold the forwarded message");
    let fresh = "fresh message after peer cancellation";
    let next = sender.call_ok(
        "agent.send",
        json!({ "to": target, "text": fresh, "request_id": "peer-cancel-fresh", "wait_for": "delivery" }),
    );
    assert_eq!(next["id"], "m2@peer", "{next}");
    assert_eq!(next["recipient"]["reference"], target, "{next}");
    assert_eq!(next["message"]["delivery"]["status"], "success", "{next}");
    let expected = [format!("📨 Message m2 from command line\n{fresh} ")];
    assert!(wait_until(secs(10), || peer.submitted_messages() == expected));
    let input = std::fs::read(&keys).unwrap();
    assert!(
        !input
            .windows(text.len())
            .any(|part| part == text.as_bytes())
    );
    assert_eq!(process_identity(worker.pid), worker.process);
}

#[test]
fn an_unwaited_peer_failure_reports_one_qualified_notice_after_retry() {
    let origin = TestHome::new("notice-origin");
    let peer = TestHome::new("notice-peer");
    let origin_id = name_machine(&origin, "origin");
    let peer_id = name_machine(&peer, "peer");
    let boss = origin.start_named_fake("boss", &[]);
    let worker = peer.start_named_fake("worker", &[]);
    assert_eq!(boss.id, worker.id, "machine-local IDs should collide");
    peer.run_facade_ok(&["type", &worker.address, "draft on the peer"]);
    assert!(wait_for_screen_text(
        &peer,
        &worker.address,
        "draft on the peer"
    ));
    let bridge = ObservedMachineLink::open(&origin, &peer);
    wait_for_route(&origin, &peer_id, &[&peer_id]);
    wait_for_route(&peer, &origin_id, &[&origin_id]);
    let mut sender = McpTestClient::open(&origin, &boss.id);
    let admitted = sender.call(
        "send_message",
        json!({ "to": worker.address, "text": "one peer message" }),
    );
    assert_eq!(admitted["status"], "success", "{admitted}");
    assert_eq!(
        admitted["data"],
        json!({ "id": "m1@peer", "delivery": "waiting_in_inbox" }),
        "{admitted}"
    );
    let original = observed_frame(&bridge.from_front, "the original peer send", |frame| {
        frame["method"] == "forward" && frame["params"]["params"]["op"] == "agent.send"
    });
    assert_eq!(
        original["params"]["params"]["args"]["wait_for"], "inbox",
        "{original}"
    );
    assert_eq!(
        original["params"]["caller"]["agent"],
        json!({ "machine_id": origin_id, "agent_id": boss.id }),
        "{original}"
    );

    // Replay the same business request on the authenticated peer link, as a delivery wait.
    // Use a new frame ID for the response and keep the original caller and request ID.
    let mut retry = original.clone();
    let retry_id = 424_242;
    retry["id"] = json!(retry_id);
    retry["params"]["params"]["args"]["wait_for"] = json!("delivery");
    retry["params"]["params"]["args"]["time_left_ms"] = json!(20_000);
    let request_id = original["params"]["params"]["args"]["request_id"]
        .as_str()
        .expect("the business request ID");
    writeln!(bridge.peer_socket.try_clone().unwrap(), "{retry}").unwrap();
    assert!(
        wait_until(secs(8), || peer
            .daemon_log()
            .contains(&format!("request {request_id} again"))),
        "the waited replay did not join the original: {}",
        peer.daemon_log()
    );
    peer.run_facade_ok(&["stop", &worker.address]);

    // Read the frames once, keeping both the correlated retry receipt and any background notice.
    let mut replay = None;
    let mut forwarded = Vec::new();
    let deadline = Instant::now() + secs(8);
    while let Ok(ObservedFrame { body: frame, .. }) = bridge
        .from_peer
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
    {
        if frame["id"] == retry_id && frame.get("method").is_none() {
            replay = Some(frame);
        } else if frame["method"] == "forward"
            && frame["params"]["params"]["op"] == "internal.deliver_notice"
        {
            forwarded.push(frame);
        }
    }
    let replay = replay.expect("the peer answers the waited replay");
    assert_eq!(replay["result"]["id"], "m1@peer", "{replay}");
    assert_eq!(replay["result"]["repeated"], true, "{replay}");
    assert_eq!(
        replay["result"]["message"]["delivery"]["reason"], "ended",
        "{replay}"
    );
    assert_eq!(
        forwarded.len(),
        1,
        "expected one peer notice: {forwarded:?}"
    );
    let notice = &forwarded[0]["params"];
    assert_eq!(notice["route"], json!([origin_id]), "{notice}");
    assert_eq!(
        notice["caller"],
        json!({ "kind": "terminal", "machine_id": peer_id }),
        "{notice}"
    );
    let args = &notice["params"]["args"];
    assert_eq!(
        args["recipient"],
        json!({ "machine_id": origin_id, "agent_id": boss.id })
    );
    let facts = &args["notice"];
    assert_eq!(facts["kind"], "send_failed", "{facts}");
    assert_eq!(
        facts["target"],
        json!({ "machine_id": peer_id, "agent_id": worker.id })
    );
    assert_eq!(
        facts["message"],
        json!({ "machine_id": peer_id, "message_id": "m1" })
    );
    assert_eq!(facts["delivery"]["status"], "failure", "{facts}");
    assert_eq!(facts["delivery"]["reason"], "ended", "{facts}");
    assert_eq!(facts["delivery"]["text_written"], "none", "{facts}");
    let withdrawn = replay["result"]["withdrawn"].as_bool().unwrap_or(false);
    assert_eq!(facts["withdrawn"], withdrawn, "{facts}");
    let ack = observed_frame(&bridge.from_front, "the accepted notice", |frame| {
        frame["id"] == forwarded[0]["id"] && frame.get("method").is_none()
    });
    assert_eq!(ack["result"], json!({}), "{ack}");
    let denied = connect(&origin).call("internal.deliver_notice", args.clone());
    assert_eq!(error_reason(&denied), "refused", "{denied}");

    let terminal = origin.submitted_messages();
    assert_eq!(terminal.len(), 1, "{terminal:?}");
    assert!(terminal[0].starts_with("🔔"), "{terminal:?}");
    assert!(
        terminal[0].contains("a1@peer") && terminal[0].contains("m1@peer"),
        "{terminal:?}"
    );
    let read = sender.call("read_messages", json!({ "last": 10 }));
    let rows = read["data"]["messages"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{read}");
    let row = &rows[0];
    assert_eq!(
        row,
        &json!({
            "id": "m1", "from": "facade", "from_name": "Facade",
            "at": row["at"], "text": row["text"]
        }),
        "{read}"
    );
    let text = row["text"].as_str().unwrap();
    assert!(
        text.contains("a1@peer") && text.contains("m1@peer"),
        "{read}"
    );
    assert!(text.contains("submission key"), "{read}");
    if withdrawn {
        assert!(text.contains("resend"), "{read}");
    } else {
        assert!(text.contains("terminal before resending"), "{read}");
    }
    assert!(peer.submitted_messages().is_empty());
}

/// A v1 peer without notice support rejects the notice and continues to serve the authenticated link.
#[test]
#[ignore = "requires a Facade Framework v1 peer without notice support in FACADE_TEST_FRAMEWORK_PEER_WITHOUT_NOTICE"]
fn a_v1_peer_without_notice_support_keeps_the_link() {
    let peer_program = std::path::PathBuf::from(
        std::env::var_os("FACADE_TEST_FRAMEWORK_PEER_WITHOUT_NOTICE")
            .expect("the absolute path to the Facade Framework peer binary"),
    );
    assert!(
        peer_program.is_absolute() && peer_program.is_file(),
        "{peer_program:?}"
    );
    let current = TestHome::new("notice-current");
    let peer = TestHome::new("notice-peer");
    let current_id = name_machine(&current, "current");
    let worker = current.start_named_fake("worker", &[]);
    let started = run_using_ok(
        &peer,
        &peer_program,
        &["start", "-d", "--name", "boss", "fake"],
    );
    let boss = peer.started_agent(&started);
    let peer_id = peer.hello_result().unwrap()["machine_id"]
        .as_str()
        .unwrap()
        .to_owned();
    run_using_ok(
        &peer,
        &peer_program,
        &["machine", "rename", &peer_id.replace('-', ""), "peer"],
    );
    assert!(wait_for_screen_text(&peer, "boss", "❯"));

    let bridge = ObservedMachineLink::open(&current, &peer);
    wait_for_route(&current, &peer_id, &[&peer_id]);
    wait_for_route(&peer, &current_id, &[&current_id]);
    let hello = observed_frame(&bridge.from_front, "the v1 greeting", |frame| {
        frame["method"] == "hello"
    });
    let welcome = observed_frame(&bridge.from_peer, "the peer's v1 welcome", |frame| {
        frame["id"] == hello["id"] && frame.get("method").is_none()
    });
    assert_eq!(welcome["result"]["api_version"], 1, "{welcome}");
    let ops = welcome["result"]["ops"].as_array().unwrap();
    assert!(
        ops.contains(&json!("internal.deliver_wait_notice")),
        "{welcome}"
    );
    assert!(
        !ops.contains(&json!("internal.deliver_notice")),
        "{welcome}"
    );

    current.run_facade_ok(&["type", &worker.address, "existing draft"]);
    assert!(wait_for_screen_text(
        &current,
        &worker.address,
        "existing draft"
    ));
    let mut sender = McpTestClient::open_configured(&peer, &boss.id);
    let admitted = sender.call(
        "send_message",
        json!({ "to": worker.address, "text": "fail across versions" }),
    );
    assert_eq!(admitted["status"], "success", "{admitted}");
    assert_eq!(
        admitted["data"]["delivery"], "waiting_in_inbox",
        "{admitted}"
    );
    current.run_facade_ok(&["stop", &worker.address]);

    let notice = observed_frame(
        &bridge.from_front,
        "the new notice on the v1 link",
        |frame| {
            frame["method"] == "forward"
                && frame["params"]["params"]["op"] == "internal.deliver_notice"
        },
    );
    assert_eq!(notice["params"]["route"], json!([peer_id]), "{notice}");
    assert_eq!(
        notice["params"]["params"]["args"]["notice"]["kind"], "send_failed",
        "{notice}"
    );
    let refusal = observed_frame(&bridge.from_peer, "the peer's refusal", |frame| {
        frame["id"] == notice["id"] && frame.get("method").is_none()
    });
    assert_eq!(error_reason(&refusal), "invalid_argument", "{refusal}");
    assert_eq!(
        refusal["error"]["message"], "unknown operation internal.deliver_notice",
        "{refusal}"
    );
    assert!(peer.submitted_messages().is_empty());

    let text = "a regular message on the same link";
    let result = connect(&current).call_ok(
        "agent.send",
        json!({
            "to": { "machine_id": peer_id, "agent_id": boss.id }, "text": text,
            "wait_for": "delivery",
        }),
    );
    assert_eq!(
        result["message"]["delivery"]["status"], "success",
        "{result}"
    );
    let sent = observed_frame(
        &bridge.from_front,
        "the existing operation on that link",
        |frame| frame["method"] == "forward" && frame["params"]["params"]["op"] == "agent.send",
    );
    assert_eq!(sent["params"]["params"]["args"]["text"], text, "{sent}");
    let received = observed_frame(&bridge.from_peer, "the peer's delivery result", |frame| {
        frame["id"] == sent["id"] && frame.get("method").is_none()
    });
    assert_eq!(
        received["result"]["message"]["delivery"]["status"], "success",
        "{received}"
    );
    let submissions = peer.submitted_messages();
    assert_eq!(submissions.len(), 1, "{submissions:?}");
    assert!(submissions[0].ends_with(text), "{submissions:?}");
}

#[test]
fn peers_keep_the_wait_and_start_result_notice_shapes() {
    let origin = TestHome::new("legacy-notice-origin");
    let peer = TestHome::new("legacy-notice-peer");
    peer.start_facade_with(&[
        ("FAKECLI_STATUS", "1"),
        ("FACADE_TEST_GATES", "before-prompt-delivery"),
    ]);
    let origin_id = name_machine(&origin, "origin");
    let peer_id = name_machine(&peer, "peer");
    let boss = origin.start_named_fake("boss", &[]);
    let boss_ref = json!({ "machine_id": origin_id, "agent_id": boss.id });
    let bridge = ObservedMachineLink::open(&origin, &peer);
    wait_for_route(&origin, &peer_id, &[&peer_id]);
    wait_for_route(&peer, &origin_id, &[&origin_id]);
    let mut creator = McpTestClient::open(&origin, &boss.id);
    let start = creator.call(
        "start_agent",
        json!({ "name": "blocked", "cli": "fake", "machine": "peer", "folder": peer.project }),
    );
    assert_eq!(start["status"], "success", "{start}");
    let blocked = start["data"]["id"].as_str().unwrap();
    assert!(wait_for_screen_text(&peer, blocked, "❯"));
    peer.run_facade_ok(&[
        "type",
        blocked,
        "/fake block question Which branch?",
        "--enter",
    ]);

    let start = creator.call(
        "start_agent",
        json!({
            "name": "first-prompt", "cli": "fake", "machine": "peer", "folder": peer.project,
            "prompt": "do not deliver this",
        }),
    );
    assert_eq!(start["status"], "success", "{start}");
    let first_prompt = start["data"]["id"].as_str().unwrap();
    let request = observed_frame(
        &bridge.from_front,
        "the start with a first prompt",
        |frame| {
            frame["params"]["params"]["op"] == "agent.start"
                && frame["params"]["params"]["args"]["name"] == "first-prompt"
        },
    );
    let reserved = &request["params"]["start_result"];
    assert_eq!(reserved["machine_id"], origin_id, "{request}");
    let notice_id = reserved["message_id"]
        .as_str()
        .expect("the reserved notice number");
    peer.wait_for_gate("before-prompt-delivery");
    peer.run_facade_ok(&["stop", first_prompt]);
    peer.wait_for_agent_end("first-prompt");
    peer.release_gate("before-prompt-delivery");

    let result = observed_frame(&bridge.from_peer, "the forwarded start failure", |frame| {
        frame["params"]["params"]["op"] == "internal.deliver_start_result"
    });
    let args = &result["params"]["params"]["args"];
    assert_eq!(args.as_object().unwrap().len(), 2, "{args}");
    assert_eq!(args["recipient"], boss_ref);
    let message = &args["message"];
    assert_eq!(message["message_id"], notice_id, "{message}");
    assert_eq!(message["from"], "facade", "{message}");
    let outcome = &message["result"];
    assert_eq!(outcome["agent"]["process"], "ended", "{outcome}");
    assert_eq!(
        outcome["agent"]["reference"],
        json!({
            "machine_id": peer_id, "agent_id": first_prompt.split_once('@').unwrap().0,
        })
    );
    assert_eq!(
        outcome["prompt"]["delivery"]["reason"], "ended",
        "{outcome}"
    );

    let wait = observed_frame(
        &bridge.from_peer,
        "the forwarded permission notice",
        |frame| frame["params"]["params"]["op"] == "internal.deliver_wait_notice",
    );
    assert_eq!(
        wait["params"]["params"]["args"],
        json!({
            "recipient": boss_ref, "name": "blocked", "kind": "question",
            "waiting": { "machine_id": peer_id, "agent_id": blocked.split_once('@').unwrap().0 },
        }),
        "{wait}"
    );
    assert!(wait_until(secs(8), || origin.submitted_messages().len() >= 2));
    let terminal = origin.submitted_messages();
    assert_eq!(terminal.len(), 2, "{terminal:?}");
    assert!(terminal.iter().any(|text| text.contains(first_prompt)));
    assert!(terminal.iter().any(|text| text.contains(blocked)));
}

/// Once the peer accepts raw input, a cut link can hide the result while the bytes still arrive.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the test gate of debug builds")]
fn raw_input_on_a_cut_peer_link_reports_unknown_and_arrives_once() {
    let local = TestHome::new("raw-cut-origin");
    let peer = TestHome::new("raw-cut-peer");
    install_machine_ssh(
        &[("origin", &local), ("peer", &peer)],
        &test_binaries().facade,
    );
    let gate = "before-type-input";
    peer.start_facade_with(&[("FACADE_TEST_GATES", gate)]);
    name_machine(&local, "origin");
    let peer_id = name_machine(&peer, "peer");
    let keys = peer.project.join("raw-keys");
    let worker = peer.start_fake_with("worker", &[("FAKECLI_KEYS", keys.to_str().unwrap())]);
    let reference = peer.inspect_agent(&worker.address)["agent"]["reference"].clone();
    assert!(wait_until(LOADED_TIMEOUT, || keys.is_file()));
    let link = MachineLink::open(&local, "peer", &peer);
    wait_for_route(&local, &peer_id, &[&peer_id]);

    let text = "raw input 界";
    let bytes = format!("{text}\r");
    let mut origin = connect(&local);
    let input = origin.send(
        "call",
        json!({
            "op": "agent.type",
            "args": { "target": reference,
                "input": { "kind": "raw", "raw": facade_base::base64::encode(bytes.as_bytes()) } },
        }),
    );
    peer.wait_for_gate(gate);
    // The forwarded request is executing on the peer, with no terminal bytes written yet.
    assert!(std::fs::read(&keys).unwrap().is_empty());
    drop(link);
    let lost = origin
        .wait_for_response(input, LOADED_TIMEOUT)
        .expect("the origin reports the cut peer link");
    assert_eq!(lost["id"], input, "{lost}");
    assert_eq!(error_reason(&lost), "unavailable", "{lost}");
    let details = &lost["error"]["data"]["details"];
    assert_eq!(details["execution"], "outcome_unknown", "{lost}");
    assert_eq!(details["machine"]["machine_id"], peer_id, "{lost}");
    assert!(std::fs::read(&keys).unwrap().is_empty());

    peer.release_gate(gate);
    assert!(wait_until(LOADED_TIMEOUT, || peer.submitted_messages() == [text]));
    assert_eq!(std::fs::read(&keys).unwrap(), bytes.as_bytes());
    assert_eq!(process_identity(worker.pid), worker.process);

    let _link = MachineLink::open(&local, "peer", &peer);
    wait_for_route(&local, &peer_id, &[&peer_id]);
    let screen = origin.call_ok("agent.screen", json!({ "target": reference }));
    assert!(screen["text"].as_str().unwrap().contains(text), "{screen}");
    let next = "new input after reconnect";
    type_raw(&mut origin, &worker.address, &format!("{next}\r"));
    assert!(wait_until(LOADED_TIMEOUT, || peer.submitted_messages() == [text, next]));
    assert_eq!(
        std::fs::read(&keys).unwrap(),
        format!("{bytes}{next}\r").as_bytes()
    );
}

/// Only a forwarded call may read the holder's internal agent records.
#[test]
fn authenticated_peer_lists_exact_holder_records_and_local_access_is_refused() {
    let local = TestHome::new("records-origin");
    let peer = TestHome::new("records-peer");
    let local_id = name_machine(&local, "origin");
    let peer_id = name_machine(&peer, "peer");
    let local_run = local.start_fake("worker");
    let peer_run = peer.start_fake("worker");
    assert_eq!(local_run.id, peer_run.id);
    assert_ne!(local_run.address, peer_run.address);
    let expected = json!({ "machine_id": peer_id, "agent_id": peer_run.id });
    let bridge = ObservedMachineLink::open(&local, &peer);
    wait_for_route(&local, &peer_id, &[&peer_id]);

    let mut person = connect(&local);
    let listed = person.call_ok(
        "agent.list",
        json!({ "scope": { "kind": "machine", "machine": peer_id } }),
    );
    let listed = listed["agents"]
        .as_array()
        .expect("the selected peer's roster");
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0]["reference"], expected);
    assert_eq!(listed[0]["address"], peer_run.address);
    let request = observed_frame(&bridge.from_front, "the forwarded record query", |frame| {
        frame["method"] == "forward" && frame["params"]["params"]["op"] == "internal.agent_records"
    });
    assert_eq!(
        request["params"]["caller"],
        json!({ "kind": "terminal", "machine_id": local_id }),
        "{request}"
    );
    assert_eq!(request["params"]["route"], json!([peer_id]), "{request}");
    assert_eq!(
        request["params"]["params"]["args"],
        json!({ "active": true }),
        "{request}"
    );
    let response = observed_frame(
        &bridge.from_peer,
        "the holder's correlated records",
        |frame| frame["id"] == request["id"],
    );
    let records = response["result"].as_array().expect("the holder's records");
    assert_eq!(records.len(), 1, "{response}");
    assert_eq!(records[0]["agent"]["reference"], expected, "{response}");
    assert_eq!(
        records[0]["agent"]["address"], peer_run.address,
        "{response}"
    );
    assert_eq!(records[0]["agent"]["pid"], peer_run.pid, "{response}");

    // DAPI-11: the name resolves at the holder even with an agent of the same name and number here.
    let named = person.call_ok("agent.inspect", json!({ "target": "worker@peer" }));
    assert_eq!(named["agent"]["reference"], expected, "{named}");

    let denied = connect(&peer).call("internal.agent_records", json!({ "active": true }));
    assert_eq!(error_reason(&denied), "refused", "{denied}");
    assert!(denied.get("result").is_none(), "{denied}");
    assert_eq!(
        denied["error"]["message"],
        "internal.agent_records is unavailable to this client"
    );
    assert!(alive(&peer_run.process) && alive(&local_run.process));
}

/// A person's named-machine resume query reads the holder's record through the authenticated
/// peer. The same internal operation is unavailable over the local client connection.
#[test]
fn an_authenticated_peer_reads_the_holders_exact_resumable_session() {
    let origin = TestHome::new("resume-records-origin");
    let holder = TestHome::new("resume-records-holder");
    let origin_id = name_machine(&origin, "origin");
    let holder_id = name_machine(&holder, "holder");
    let local_session = "86da4482-2bae-4a45-b193-a5664c19826a";
    let holder_session = "065e033f-12fe-4bac-9870-dc4e3d4971af";
    let local = origin.start_named_fake("worker", &[("FAKECLI_SESSION", local_session)]);
    let remote = holder.start_named_fake("worker", &[("FAKECLI_SESSION", holder_session)]);
    assert_eq!(local.id, remote.id);
    for (home, agent, session) in [
        (&origin, &local, local_session),
        (&holder, &remote, holder_session),
    ] {
        assert!(wait_until(LOADED_TIMEOUT, || home
            .inspect_agent(&agent.address)["agent"]["session"]
            == session));
        home.run_facade_ok(&["stop", &agent.address]);
        let stopped = home.inspect_agent(&agent.address);
        assert_eq!(stopped["agent"]["process"], "ended", "{stopped}");
        assert_eq!(stopped["agent"]["session"], session, "{stopped}");
    }
    let bridge = ObservedMachineLink::open(&origin, &holder);
    wait_for_route(&origin, &holder_id, &[&holder_id]);
    let listed = connect(&origin).call_ok(
        "agent.resume_list",
        json!({ "scope": { "kind": "machine", "machine": holder_id } }),
    );
    let request = observed_frame(
        &bridge.from_front,
        "the forwarded resume records query",
        |frame| {
            frame["method"] == "forward"
                && frame["params"]["params"]["op"] == "internal.resume_records"
        },
    );
    assert_eq!(request["params"]["params"]["args"], json!({}), "{request}");
    assert_eq!(request["params"]["route"], json!([holder_id]), "{request}");
    assert_eq!(
        request["params"]["caller"],
        json!({ "kind": "terminal", "machine_id": origin_id }),
        "{request}"
    );
    let reply = observed_frame(&bridge.from_peer, "the holder's resume records", |frame| {
        frame["id"] == request["id"] && frame.get("method").is_none()
    });
    let reference = json!({ "machine_id": holder_id, "agent_id": remote.id });
    for rows in [&reply["result"], &listed["items"]] {
        let [item] = rows
            .as_array()
            .expect("the holder's resume candidates")
            .as_slice()
        else {
            panic!("expected only the holder's record: {rows}");
        };
        assert_eq!(
            item["target"],
            json!({ "kind": "agent", "reference": reference }),
            "{item}"
        );
        assert_eq!(item["agent"], reference, "{item}");
        assert_eq!(item["machine_id"], holder_id, "{item}");
        assert_eq!(item["session"], holder_session, "{item}");
        assert_eq!(item["name"], "worker", "{item}");
        assert_eq!(item["stopped"], true, "{item}");
    }
    let denied = connect(&holder).call("internal.resume_records", json!({}));
    assert_eq!(error_reason(&denied), "refused", "{denied}");
    assert!(denied.get("result").is_none(), "{denied}");
}

/// A managed creator receives one reserved receipt when its remote child's first prompt fails.
#[test]
fn a_remote_childs_first_prompt_result_reaches_its_creator_once() {
    let origin = TestHome::new("start-result-origin");
    let holder = TestHome::new("start-result-holder");
    holder.start_facade_with(&[("FACADE_TEST_GATES", "before-prompt-delivery")]);
    let launches = holder.project.join("child-launches");
    std::fs::write(
        holder.path.join("facade.json"),
        json!({ "clis": { "fake": { "command": test_binaries().fakecli, "env": {
            "FAKECLI_LOG": holder.fake_log, "FAKECLI_STARTS": launches,
        } } } })
        .to_string(),
    )
    .unwrap();
    let origin_id = name_machine(&origin, "origin");
    let holder_id = name_machine(&holder, "holder");
    let creator = origin.start_named_fake("creator", &[]);
    let creator_ref = json!({ "machine_id": origin_id, "agent_id": creator.id });
    let bridge = ObservedMachineLink::open(&origin, &holder);
    wait_for_route(&origin, &holder_id, &[&holder_id]);
    wait_for_route(&holder, &origin_id, &[&origin_id]);

    let mut caller = McpTestClient::open_configured(&origin, &creator.id);
    let prompt = "finish the remote fixture";
    let started = caller.call(
        "start_agent",
        json!({
            "cli": "fake", "name": "child", "machine": holder_id,
            "folder": holder.project, "prompt": prompt,
        }),
    );
    assert_eq!(started["status"], "success", "{started}");
    assert_eq!(started["data"]["machine_id"], holder_id, "{started}");
    let start = observed_frame(&bridge.from_front, "the managed remote start", |frame| {
        frame["method"] == "forward" && frame["params"]["params"]["op"] == "agent.start"
    });
    assert_eq!(start["params"]["caller"]["kind"], "agent", "{start}");
    assert_eq!(start["params"]["caller"]["agent"], creator_ref, "{start}");
    assert_eq!(start["params"]["route"], json!([holder_id]), "{start}");
    assert_eq!(
        start["params"]["params"]["args"]["prompt"], prompt,
        "{start}"
    );
    let start_reply = observed_frame(&bridge.from_peer, "the holder's start receipt", |frame| {
        frame["id"] == start["id"] && frame.get("method").is_none()
    });
    let receipt = &start_reply["result"];
    assert_eq!(
        receipt["result_message_machine_id"], origin_id,
        "{start_reply}"
    );
    let receipt_id = receipt["result_message_id"]
        .as_str()
        .expect("the reserved receipt ID");
    let expected_receipt = json!({ "machine_id": origin_id, "message_id": receipt_id });
    assert_eq!(start["params"]["start_result"], expected_receipt, "{start}");
    let address = started["data"]["id"].as_str().expect("the child's address");
    assert_eq!(address, format!("{}@holder", creator.id), "{started}");
    let child = holder.inspect_agent(address)["agent"].clone();
    let pid = child["pid"].as_i64().expect("the holder's CLI has a PID") as i32;
    let process = process_identity(pid);
    let child_ref = json!({ "machine_id": holder_id, "agent_id": creator.id });
    assert_eq!(child["reference"], child_ref, "{child}");
    assert_eq!(child["creator"], creator_ref, "{child}");
    assert_eq!(child["process"], "running", "{child}");
    assert!(alive(&process));

    // The holder cannot begin the prompt's paste or start its delivery clock at this gate.
    // Let the person's stop settle the child first. The live creator still owns the result.
    holder.wait_for_gate("before-prompt-delivery");
    holder.run_facade_ok(&["stop", address]);
    let ended = holder.inspect_agent(address)["agent"].clone();
    assert_eq!(ended["reference"], child_ref, "{ended}");
    assert_eq!(ended["process"], "ended", "{ended}");
    assert!(ended["exit"].is_object(), "{ended}");
    holder.release_gate("before-prompt-delivery");

    let forwarded = observed_frame(&bridge.from_peer, "the holder's start outcome", |frame| {
        frame["method"] == "forward"
            && frame["params"]["params"]["op"] == "internal.deliver_start_result"
    });
    assert_eq!(
        forwarded["params"]["route"],
        json!([origin_id]),
        "{forwarded}"
    );
    assert_eq!(
        forwarded["params"]["caller"],
        json!({ "kind": "terminal", "machine_id": holder_id }),
        "{forwarded}"
    );
    let args = &forwarded["params"]["params"]["args"];
    assert_eq!(args["recipient"], creator_ref, "{args}");
    let message = &args["message"];
    assert_eq!(message["message_ref"], expected_receipt, "{message}");
    assert_eq!(message["message_id"], receipt_id, "{message}");
    assert_eq!(message["from"], "facade", "{message}");
    assert_eq!(message["to"], creator.id, "{message}");
    let outcome = &message["result"];
    assert_eq!(outcome["agent"]["reference"], child_ref, "{outcome}");
    assert_eq!(outcome["agent"]["process"], "ended", "{outcome}");
    assert_eq!(outcome["agent"]["exit"], ended["exit"], "{outcome}");
    let delivery = &outcome["prompt"]["delivery"];
    assert_eq!(delivery["status"], "failure", "{delivery}");
    assert_eq!(delivery["reason"], "ended", "{delivery}");
    assert!(delivery.get("delivered_via").is_none(), "{delivery}");
    assert_eq!(delivery["text_written"], "none", "{delivery}");
    assert_eq!(delivery["enter_written"], false, "{delivery}");
    let answer = observed_frame(
        &bridge.from_front,
        "the creator host's acknowledgement",
        |frame| frame["id"] == forwarded["id"] && frame.get("method").is_none(),
    );
    assert_eq!(answer["result"], json!({}), "{answer}");

    // The same authenticated holder can only report an agent on its own machine.
    let mut foreign = forwarded.clone();
    let probe_id = 9_000_001;
    foreign["id"] = json!(probe_id);
    foreign["params"]["params"]["args"]["message"]["result"]["agent"]["reference"]["machine_id"] =
        json!(origin_id);
    writeln!(&bridge.front_socket, "{foreign}").unwrap();
    let refused = observed_frame(
        &bridge.from_front,
        "the refusal of a foreign start result",
        |frame| frame["id"] == probe_id && frame.get("method").is_none(),
    );
    assert_eq!(error_reason(&refused), "refused", "{refused}");
    assert_eq!(
        refused["error"]["message"],
        "The start result does not belong to the forwarding machine and local recipient",
        "{refused}"
    );

    let read = caller.call("read_messages", json!({ "last": 10 }));
    assert_eq!(read["status"], "success", "{read}");
    let [row] = read["data"]["messages"].as_array().unwrap().as_slice() else {
        panic!("expected exactly one start result: {read}");
    };
    let prompt_id = outcome["prompt"]["message_id"]
        .as_str()
        .expect("the prompt's ID");
    let title = format!("child ({address}) has started.");
    let summary = format!(
        "Your prompt {prompt_id}@holder could not be delivered. Nothing was entered in the terminal."
    );
    assert_eq!(row["id"], receipt_id, "{row}");
    assert_eq!(row["from"], "facade", "{row}");
    let heading = format!("{title}\n");
    let body = row["text"]
        .as_str()
        .and_then(|text| text.strip_prefix(heading.as_str()))
        .unwrap_or_else(|| panic!("the start result has no heading: {row}"));
    assert!(body.lines().any(|line| line == summary), "{row}");
    let why = format!("{address} ended before the message was delivered.");
    assert!(body.lines().any(|line| line == why), "{row}");
    assert_eq!(
        origin.submitted_messages(),
        [format!("🔔 Facade (cannot reply) · {title}\n{body} ")]
    );
    assert!(holder.submitted_messages().is_empty());
    assert_eq!(
        std::fs::read_to_string(&launches)
            .unwrap()
            .lines()
            .collect::<Vec<_>>(),
        [pid.to_string()]
    );
    assert!(!alive(&process));
    assert!(alive(&creator.process));
    println!(
        "Failed start outcome {receipt_id} for {address}, launch PID {pid}. Foreign outcome refusal {refused}"
    );
}

/// The waiting child's machine sends one permission notice to its remote creator. A different
/// authenticated machine is refused before posting a notice for the same child.
#[test]
fn a_remote_childs_wait_notice_reaches_its_creator_once() {
    let origin = TestHome::new("wait-notice-origin");
    let holder = TestHome::new("wait-notice-holder");
    std::fs::write(
        holder.path.join("facade.json"),
        json!({ "clis": { "fake": { "command": test_binaries().fakecli, "env": {
            "FAKECLI_STATUS": "1", "FAKECLI_LOG": holder.fake_log,
        } } } })
        .to_string(),
    )
    .unwrap();
    let origin_id = name_machine(&origin, "origin");
    let holder_id = name_machine(&holder, "holder");
    let creator = origin.start_fake("creator");
    let creator_ref = json!({ "machine_id": origin_id, "agent_id": creator.id });
    let bridge = ObservedMachineLink::open(&origin, &holder);
    wait_for_route(&origin, &holder_id, &[&holder_id]);
    wait_for_route(&holder, &origin_id, &[&origin_id]);

    let mut caller = McpTestClient::open_configured(&origin, &creator.id);
    let started = caller.call(
        "start_agent",
        json!({ "cli": "fake", "name": "child", "machine": holder_id, "folder": holder.project }),
    );
    assert_eq!(started["status"], "success", "{started}");
    assert_eq!(started["data"]["machine_id"], holder_id, "{started}");
    // The child and creator have the same agent number on distinct machines.
    let address = format!("{}@holder", creator.id);
    assert_eq!(started["data"]["id"], address, "{started}");
    let child_ref = json!({ "machine_id": holder_id, "agent_id": creator.id });
    let mut person = connect(&holder);
    let inspect = |wire: &mut DaemonTestClient| {
        wire.call_ok("agent.inspect", json!({ "target": child_ref }))["agent"].clone()
    };
    let mut child = Value::Null;
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            child = inspect(&mut person);
            child["state"] == "idle"
        }),
        "the child did not become ready: {child}"
    );
    assert_eq!(child["reference"], child_ref, "{child}");
    assert_eq!(child["creator"], creator_ref, "{child}");
    let child_pid = child["pid"].as_i64().expect("the running child's PID") as i32;
    let child_process = process_identity(child_pid);

    // Keep the temporary peer session open with a live view of the held terminal.
    let mut viewer = connect(&origin);
    let attached = viewer.request(
        "watch",
        json!({ "topic": "attach", "args": { "target": child_ref } }),
    );
    assert_eq!(
        attached["result"]["snapshot"]["reference"], child_ref,
        "{attached}"
    );
    let question = "May I run the fixture?";
    person.call_ok(
        "agent.type",
        json!({ "target": child_ref, "input": {
            "kind": "text", "text": format!("/fake block permission {question}"), "enter": true,
        } }),
    );
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            child = inspect(&mut person);
            child["state"] == "waiting_for_you"
        }),
        "the child did not wait for the person: {child}"
    );
    let detail = json!({ "kind": "permission", "text": question });
    assert_eq!(child["state_detail"], detail, "{child}");

    let is_notice = |frame: &Value| {
        frame["method"] == "forward"
            && frame["params"]["params"]["op"] == "internal.deliver_wait_notice"
    };
    let notice = observed_frame(&bridge.from_peer, "the held-input notice", is_notice);
    let params = &notice["params"];
    assert_eq!(params["route"], json!([origin_id]), "{notice}");
    assert_eq!(
        params["caller"],
        json!({ "kind": "terminal", "machine_id": holder_id }),
        "{notice}"
    );
    assert_eq!(
        params["params"]["args"],
        json!({
            "recipient": creator_ref, "waiting": child_ref, "name": "child", "kind": "permission",
        }),
        "{notice}"
    );
    let accepted = observed_frame(&bridge.from_front, "the notice acknowledgement", |frame| {
        frame["id"] == notice["id"] && frame.get("method").is_none()
    });
    assert_eq!(accepted["result"], json!({}), "{accepted}");

    let read = caller.call("read_messages", json!({ "last": 10 }));
    assert_eq!(read["status"], "success", "{read}");
    let [row] = read["data"]["messages"].as_array().unwrap().as_slice() else {
        panic!("expected exactly one wait notice: {read}");
    };
    let notice_id = row["id"].as_str().expect("the notice message ID");
    let title = format!("child ({address}), which you started, waits for permission.");
    let report_seconds = 30;
    let detail_text = format!(
        "It has waited {report_seconds} seconds. Use `read_screen` to inspect the prompt, then `press_keys` or `type_text` to respond."
    );
    assert_eq!(row["from"], "facade", "{row}");
    assert_eq!(row["text"], format!("{title}\n{detail_text}"), "{row}");
    let submitted = [format!(
        "🔔 Facade (cannot reply) · {title}\n{detail_text} "
    )];
    assert!(
        wait_until(LOADED_TIMEOUT, || origin.submitted_messages() == submitted),
        "creator terminal submissions: {:?}",
        origin.submitted_messages()
    );

    let other = TestHome::new("wait-notice-other");
    let other_id = name_machine(&other, "other");
    let other_link = ObservedMachineLink::open(&origin, &other);
    wait_for_route(&origin, &other_id, &[&other_id]);
    let probe_id = 9_000_001;
    let mut wrong_origin = notice.clone();
    wrong_origin["id"] = json!(probe_id);
    wrong_origin["params"]["caller"]["machine_id"] = json!(other_id);
    (&other_link.front_socket)
        .write_all(format!("{wrong_origin}\n").as_bytes())
        .unwrap();
    let refused = observed_frame(
        &other_link.from_front,
        "the wrong-origin refusal",
        |frame| frame["id"] == probe_id && frame.get("method").is_none(),
    );
    assert_eq!(error_reason(&refused), "refused", "{refused}");
    assert!(refused.get("result").is_none(), "{refused}");
    assert_eq!(
        refused["error"]["message"], "the notice does not match the sending or receiving machine",
        "{refused}"
    );

    // Leave the same permission prompt open for another reporting interval.
    let deadline = Instant::now() + secs(report_seconds + 1);
    loop {
        match bridge
            .from_peer
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(frame) => assert!(!is_notice(&frame.body), "repeated notice: {}", frame.body),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
            Err(error) => panic!("the holder link closed during the wait: {error}"),
        }
    }
    assert_eq!(caller.call("read_messages", json!({ "last": 10 })), read);
    assert_eq!(origin.submitted_messages(), submitted);
    let held = inspect(&mut person);
    assert_eq!(held["state"], "waiting_for_you", "{held}");
    assert_eq!(held["state_detail"], detail, "{held}");
    assert_eq!(held["pid"], child_pid, "{held}");
    assert_eq!(process_identity(child_pid), child_process);
    assert!(alive(&child_process) && alive(&creator.process));
    println!(
        "One permission notice {notice_id} from {child_ref} to {creator_ref} (peer call {}). Wrong origin {other_id} refused: {refused}",
        notice["id"]
    );
}

/// The first hop stays authenticated while a live subscription loses and regains its provider.
#[test]
fn a_forwarded_attach_maps_live_peer_changes_and_watch_end() {
    let origin = TestHome::new("watch-front");
    let middle = TestHome::new("watch-middle");
    let provider = TestHome::new("watch-provider");
    install_machine_ssh(
        &[("middle", &middle), ("provider", &provider)],
        &test_binaries().facade,
    );
    let origin_id = name_machine(&origin, "origin");
    let middle_id = name_machine(&middle, "middle");
    let provider_id = name_machine(&provider, "provider");
    let remote_keys = provider.folder().join("forwarded-keys");
    let local_keys = origin.folder().join("local-keys");
    let remote_sizes = provider.folder().join("forwarded-sizes");
    let local_sizes = origin.folder().join("local-sizes");
    let worker = provider.start_fake_with(
        "worker",
        &[
            ("FAKECLI_KEYS", remote_keys.to_str().unwrap()),
            ("FAKECLI_SIZE_LOG", remote_sizes.to_str().unwrap()),
        ],
    );
    let decoy = origin.start_fake_with(
        "worker",
        &[
            ("FAKECLI_KEYS", local_keys.to_str().unwrap()),
            ("FAKECLI_SIZE_LOG", local_sizes.to_str().unwrap()),
        ],
    );
    assert_eq!(worker.id, decoy.id);
    assert_ne!(worker.address, decoy.address);
    let exact = provider.inspect_agent(&worker.address)["agent"]["reference"].clone();
    assert_eq!(exact["machine_id"], provider_id);
    assert!(wait_for_screen_text(&provider, &worker.address, "❯"));
    let downstream = MachineLink::open(&middle, "provider", &provider);
    wait_for_route(&middle, &provider_id, &[&provider_id]);

    let mut roster = ManualReadClient::open(&origin);
    roster.send(1, "watch", json!({ "topic": "machines", "args": {} }));
    let initial = roster.read_frame().unwrap().expect("the machine snapshot");
    assert_eq!(initial["id"], 1);
    let roster_watch = initial["result"]["watch"].as_u64().unwrap();
    let machines = initial["result"]["snapshot"]
        .as_array()
        .expect("the machine roster array");
    assert_eq!(machines.len(), 1, "{initial}");
    assert_eq!(machines[0]["machine_id"], origin_id, "{initial}");
    assert_eq!(machines[0]["connections"], json!([]), "{initial}");

    let bridge = ObservedMachineLink::open(&origin, &middle);
    let hello = observed_frame(
        &bridge.from_front,
        "the origin's machine introduction",
        |frame| frame["method"] == "hello",
    );
    assert_eq!(hello["id"], 0, "{hello}");
    assert_eq!(hello["params"]["kind"], "machine", "{hello}");
    assert_eq!(hello["params"]["api_versions"], json!([1]), "{hello}");
    assert_eq!(
        hello["params"]["machine"]["machine_id"], origin_id,
        "{hello}"
    );
    assert_eq!(hello["params"]["machine"]["name"], "origin", "{hello}");
    let connected = observed_frame(&bridge.from_front, "the handoff notification", |frame| {
        frame["method"] == "connected"
    });
    assert!(connected.get("id").is_none(), "{connected}");
    assert_eq!(connected["jsonrpc"], "2.0", "{connected}");
    assert_eq!(
        connected["params"]["machine"]["machine_id"], middle_id,
        "{connected}"
    );
    assert_eq!(
        connected["params"]["machine"]["name"], "middle",
        "{connected}"
    );
    let greeting = observed_frame(&bridge.from_peer, "the peer's machine hello", |frame| {
        frame["id"] == hello["id"]
    });
    assert_eq!(greeting["result"]["api_version"], 1, "{greeting}");
    assert_eq!(greeting["result"]["machine_id"], middle_id, "{greeting}");
    assert!(
        greeting["result"]["machine"]["boot_id"].is_string(),
        "{greeting}"
    );
    assert_eq!(
        connected["params"]["machine"]["boot_id"], greeting["result"]["machine"]["boot_id"],
        "{connected}"
    );
    let mut peer_update = false;
    let mut connection_update = false;
    while !peer_update || !connection_update {
        let frame = roster
            .read_frame()
            .unwrap()
            .expect("a machine roster update");
        assert_eq!(frame["method"], "changed", "{frame}");
        assert_eq!(frame["params"]["watch"], roster_watch, "{frame}");
        assert!(frame.get("id").is_none(), "{frame}");
        let change = &frame["params"]["change"];
        if change["kind"] != "updated" {
            continue;
        }
        let machine = &change["machine"];
        peer_update |= machine["machine_id"] == middle_id
            && machine["state"] == "online"
            && machine["route"] == json!([middle_id]);
        connection_update |= machine["machine_id"] == origin_id
            && machine["connections"]
                .as_array()
                .unwrap()
                .iter()
                .any(|connection| {
                    connection["machine_id"] == middle_id
                        && connection["initiator_machine_id"] == origin_id
                        && connection["kind"] == "temporary"
                        && connection["state"] == "connected"
                });
    }
    drop(roster);
    wait_for_route(&origin, &provider_id, &[&middle_id, &provider_id]);

    // The same introduction with a disjoint offer cannot enter the machine protocol.
    let mut invalid = ManualReadClient::before_hello(&middle);
    let mut params = hello["params"].clone();
    params["api_versions"] = json!([2]);
    invalid.send(7, "hello", params);
    let rejection = invalid
        .read_message()
        .expect("the disjoint hello is refused");
    assert_eq!(rejection["id"], 7, "{rejection}");
    assert_eq!(rejection["error"]["code"], -32000, "{rejection}");
    assert_eq!(
        error_reason(&rejection),
        "protocol_incompatible",
        "{rejection}"
    );
    assert_eq!(
        rejection["error"]["data"]["details"]["supported_api_versions"],
        json!([1]),
        "{rejection}"
    );
    invalid.send(8, "forward", json!({}));
    let refused = invalid
        .read_message()
        .expect("the unadmitted session is refused");
    assert_eq!(refused["id"], 8, "{refused}");
    assert_eq!(
        refused["error"]["message"], "Send hello before other requests",
        "{refused}"
    );
    drop(invalid);
    wait_for_route(&middle, &origin_id, &[&origin_id]);
    println!(
        "machine hello {origin_id} -> {middle_id} selected v1, disjoint offer stayed unadmitted"
    );

    let mut user = ManualReadClient::open(&origin);
    let args = json!({ "topic": "attach", "args": { "target": exact } });
    user.send(1, "watch", args.clone());
    let local = user
        .read_frame()
        .unwrap()
        .expect("the local watch snapshot");
    assert_eq!(local["id"], 1, "{local}");
    let local_watch = local["result"]["watch"].as_u64().unwrap();
    assert_eq!(local["result"]["snapshot"]["reference"], exact, "{local}");
    let forward = observed_frame(&bridge.from_front, "the forwarded watch", |frame| {
        frame["method"] == "forward"
            && frame["params"]["method"] == "watch"
            && frame["params"]["params"]["topic"] == "attach"
    });
    assert_eq!(
        forward["params"]["caller"]["machine_id"], origin_id,
        "{forward}"
    );
    assert_eq!(
        forward["params"]["params"]["args"]["target"], exact,
        "{forward}"
    );
    // A reverse request may use the same ID on this v1 link (NET-47, NET-55).
    let accepted = observed_frame(&bridge.from_peer, "the peer watch snapshot", |frame| {
        frame.get("method").is_none() && frame["id"] == forward["id"]
    });
    let peer_watch = accepted["result"]["watch"]
        .as_u64()
        .unwrap_or_else(|| panic!("Expected a watch ID in the peer reply {accepted}"));
    assert_ne!(local_watch, peer_watch);
    assert_eq!(
        accepted["result"]["snapshot"]["reference"], exact,
        "{accepted}"
    );
    let initial_size = accepted["result"]["snapshot"]["size"].clone();
    assert_eq!(local["result"]["snapshot"]["size"], initial_size, "{local}");
    let binding = accepted["result"]["view"].clone();
    let holder_boot = machine_json(&middle, &provider_id).unwrap()["boot_id"].clone();
    assert!(holder_boot.is_string(), "{holder_boot}");
    assert_eq!(binding["boot_id"], holder_boot, "{accepted}");
    assert!(binding["viewer"].is_u64(), "{accepted}");

    let marker = "output from the exact remote worker";
    assert!(wait_until(LOADED_TIMEOUT, || remote_keys.is_file()
        && local_keys.is_file()));
    assert_eq!(std::fs::read(&remote_keys).unwrap(), b"");
    assert_eq!(std::fs::read(&local_keys).unwrap(), b"");
    let mut terminal = connect(&origin);
    let input = json!({ "kind": "raw", "raw": facade_base::base64::encode(marker.as_bytes()) });
    let typed = terminal.send(
        "call",
        json!({ "op": "agent.type", "args": { "target": exact, "input": input } }),
    );
    let forwarded_input = observed_frame(&bridge.from_front, "the forwarded raw input", |frame| {
        frame["method"] == "forward" && frame["params"]["params"]["op"] == "agent.type"
    });
    let forwarded_id = forwarded_input["id"].as_u64().expect("a peer request ID");
    assert_eq!(
        forwarded_input["params"]["caller"],
        json!({ "kind": "terminal", "machine_id": origin_id }),
        "{forwarded_input}"
    );
    assert_eq!(
        forwarded_input["params"]["route"],
        json!([middle_id, provider_id]),
        "{forwarded_input}"
    );
    assert_eq!(
        forwarded_input["params"]["params"]["args"],
        json!({ "target": exact, "input": input }),
        "{forwarded_input}"
    );
    let output = |frame: &Value| {
        frame["params"]["change"]["data"]
            .as_str()
            .map(|data| facade_base::base64::decode(data).unwrap())
    };
    let mut peer_bytes = Vec::new();
    let mut peer_receipt = None;
    let peer_change = observed_frame(
        &bridge.from_peer,
        "the remote worker's id-less output",
        |frame| {
            if frame.get("method").is_none() && frame["id"] == forwarded_id {
                peer_receipt = Some(frame.clone());
                return false;
            }
            if frame["method"] != "changed"
                || frame["params"]["watch"] != peer_watch
                || frame["params"]["change"]["kind"] != "output"
            {
                return false;
            }
            assert!(frame.get("id").is_none(), "{frame}");
            peer_bytes.extend(output(frame).unwrap());
            peer_bytes
                .windows(marker.len())
                .any(|bytes| bytes == marker.as_bytes())
        },
    );
    let peer_receipt = peer_receipt.unwrap_or_else(|| {
        observed_frame(&bridge.from_peer, "the forwarded input reply", |frame| {
            frame.get("method").is_none() && frame["id"] == forwarded_id
        })
    });
    let accepted = terminal
        .wait_for_response(typed, LOADED_TIMEOUT)
        .expect("the original call answers");
    assert_eq!(
        accepted,
        json!({ "jsonrpc": "2.0", "id": typed, "result": {} }),
        "{accepted}"
    );
    assert_eq!(
        peer_receipt,
        json!({ "jsonrpc": "2.0", "id": forwarded_id, "result": {} }),
        "{peer_receipt}"
    );
    assert_eq!(std::fs::read(&remote_keys).unwrap(), marker.as_bytes());
    assert_eq!(std::fs::read(&local_keys).unwrap(), b"");
    assert_eq!(process_identity(decoy.pid), decoy.process);
    println!(
        "terminal request {typed} used peer request {forwarded_id} for {exact}, local input stayed empty"
    );
    let mut local_bytes = Vec::new();
    loop {
        let frame = user
            .read_frame()
            .unwrap()
            .expect("the local watch receives the peer output");
        assert_eq!(frame["method"], "changed", "{frame}");
        assert!(frame.get("id").is_none(), "{frame}");
        assert_eq!(frame["params"]["watch"], local_watch, "{frame}");
        if frame["params"]["change"]["kind"] != "output" {
            continue;
        }
        local_bytes.extend(output(&frame).unwrap());
        if local_bytes
            .windows(marker.len())
            .any(|bytes| bytes == marker.as_bytes())
        {
            assert_eq!(frame["params"]["change"], peer_change["params"]["change"]);
            break;
        }
    }

    // Resize the exact watch from its owning socket, then observe the holder's redraw and PTY.
    let grid_line = |size: &Value| format!("{}x{}", size["cols"], size["rows"]);
    let measured = |path: &Path| std::fs::read_to_string(path).unwrap_or_default();
    let initial_grid = grid_line(&initial_size);
    assert!(
        measured(&remote_sizes).lines().last() == Some(&initial_grid),
        "the remote process reported {}, expected {initial_grid}",
        measured(&remote_sizes)
    );
    let decoy_grid = measured(&local_sizes);
    assert!(!decoy_grid.is_empty());
    let new_size = json!({ "cols": 103, "rows": 31 });
    assert_ne!(initial_size, new_size);
    let resize_id = 9;
    user.send(
        resize_id,
        "call",
        json!({
            "op": "attach.resize", "args": { "watch": local_watch, "size": new_size },
        }),
    );
    let resize = observed_frame(&bridge.from_front, "the forwarded Attach resize", |frame| {
        frame["method"] == "forward" && frame["params"]["params"]["op"] == "internal.attach_resize"
    });
    let peer_resize = resize["id"].as_u64().expect("the peer resize request ID");
    assert_eq!(
        resize["params"]["route"],
        json!([middle_id, provider_id]),
        "{resize}"
    );
    assert_eq!(
        resize["params"]["caller"]["machine_id"], origin_id,
        "{resize}"
    );
    assert_eq!(resize["params"]["method"], "call", "{resize}");
    assert_eq!(
        resize["params"]["params"]["args"],
        json!({ "viewer": binding["viewer"], "boot_id": holder_boot, "size": new_size }),
        "{resize}"
    );
    let redraw = |frame: &Value, watch| {
        frame["method"] == "changed"
            && frame["params"]["watch"] == watch
            && frame["params"]["change"]["kind"] == "redraw"
            && frame["params"]["change"]["size"] == new_size
    };
    let mut peer_ack = false;
    let mut peer_redraw = None;
    observed_frame(
        &bridge.from_peer,
        "the holder's resize reply and redraw",
        |frame| {
            if frame.get("method").is_none() && frame["id"] == peer_resize {
                assert_eq!(
                    *frame,
                    json!({ "jsonrpc": "2.0", "id": peer_resize, "result": {} }),
                    "{frame}"
                );
                peer_ack = true;
            }
            if redraw(frame, peer_watch) {
                assert!(frame.get("id").is_none(), "{frame}");
                peer_redraw = Some(frame["params"]["change"].clone());
            }
            peer_ack && peer_redraw.is_some()
        },
    );
    let mut local_ack = false;
    let mut local_redraw = false;
    while !local_ack || !local_redraw {
        let frame = user
            .read_frame()
            .unwrap()
            .expect("the owning watch stays open");
        if frame["id"] == resize_id {
            assert_eq!(
                frame,
                json!({ "jsonrpc": "2.0", "id": resize_id, "result": {} }),
                "{frame}"
            );
            local_ack = true;
        }
        if redraw(&frame, local_watch) {
            assert!(frame.get("id").is_none(), "{frame}");
            assert_eq!(frame["params"]["change"], *peer_redraw.as_ref().unwrap());
            local_redraw = true;
        }
    }
    let new_grid = grid_line(&new_size);
    assert!(
        wait_until(LOADED_TIMEOUT, || measured(&remote_sizes).lines().last()
            == Some(&new_grid)),
        "the remote process reported {}, expected {new_grid}",
        measured(&remote_sizes)
    );
    assert_eq!(process_identity(worker.pid), worker.process);
    assert_eq!(measured(&local_sizes), decoy_grid);
    println!(
        "Attach resize {resize_id} forwarded as {peer_resize} to {exact}, watch {peer_watch} redrew as local {local_watch}, PID {} measured {} -> {}",
        worker.pid, initial_grid, new_grid
    );

    drop(downstream);
    let ended = observed_frame(
        &bridge.from_peer,
        "the peer ends its forwarded watch",
        |frame| frame["method"] == "watch_ended" && frame["params"]["watch"] == peer_watch,
    );
    assert!(ended.get("id").is_none(), "{ended}");
    assert_eq!(ended["params"]["watch"], peer_watch, "{ended}");
    assert_eq!(
        ended["params"]["error"]["data"]["reason"], "unavailable",
        "{ended}"
    );
    loop {
        let frame = user
            .read_frame()
            .unwrap()
            .expect("the owning local watch ends");
        assert!(frame.get("id").is_none(), "{frame}");
        assert_eq!(frame["params"]["watch"], local_watch, "{frame}");
        if frame["method"] == "watch_ended" {
            assert_eq!(
                frame["params"]["error"]["data"]["reason"],
                ended["params"]["error"]["data"]["reason"],
                "{frame}"
            );
            break;
        }
        assert_eq!(frame["method"], "changed", "{frame}");
    }
    wait_for_route(&origin, &middle_id, &[&middle_id]);
    let _downstream = MachineLink::open(&middle, "provider", &provider);
    wait_for_route(&origin, &provider_id, &[&middle_id, &provider_id]);
    user.send(2, "watch", args);
    let fresh = user
        .read_frame()
        .unwrap()
        .expect("a new watch after the provider returns");
    assert_eq!(fresh["id"], 2, "{fresh}");
    let fresh_watch = fresh["result"]["watch"]
        .as_u64()
        .expect("the fresh watch ID");
    assert_ne!(fresh_watch, local_watch);
    let snapshot = &fresh["result"]["snapshot"];
    assert_eq!(snapshot["reference"], exact, "{fresh}");
    let redraw = facade_base::base64::decode(snapshot["redraw"].as_str().unwrap()).unwrap();
    assert!(
        redraw
            .windows(marker.len())
            .any(|bytes| bytes == marker.as_bytes()),
        "{fresh}"
    );
    assert_eq!(process_identity(worker.pid), worker.process);
}

/// Losing the link does not replace its remote CLI or retarget calls to a same-named local run.
#[test]
fn a_lost_route_recovers_to_the_same_live_remote_terminal() {
    let local = TestHome::new("route-recover-local");
    let peer = TestHome::new("route-recover-peer");
    install_machine_ssh(
        &[("origin", &local), ("peer", &peer)],
        &test_binaries().facade,
    );
    name_machine(&local, "origin");
    let peer_id = name_machine(&peer, "peer");
    let worker = peer.start_fake("worker");
    let decoy = local.start_fake("worker");
    assert_eq!(worker.id, decoy.id);
    assert_ne!(worker.address, decoy.address);

    let original = peer.inspect_agent(&worker.address)["agent"].clone();
    let reference = &original["reference"];
    assert_eq!(reference["machine_id"], peer_id);
    let daemon = peer.lock_record("daemon").unwrap();
    let keeper = peer.lock_record("keeper").unwrap();
    let link = MachineLink::open(&local, "peer", &peer);
    wait_for_route(&local, &peer_id, &[&peer_id]);
    let mut origin = connect(&local);
    let inspect = |origin: &mut DaemonTestClient| {
        origin.call_ok("agent.inspect", json!({ "target": reference }))["agent"].clone()
    };
    let reachable = inspect(&mut origin);
    assert_eq!(reachable["reference"], *reference);
    assert_eq!(reachable["pid"], worker.pid);
    local.run_facade_ok(&["type", &worker.address, "from before the cut"]);
    assert!(wait_for_screen_text(
        &peer,
        &worker.address,
        "❯ from before the cut"
    ));
    assert!(peer.submitted_messages().is_empty());

    drop(link);
    assert!(
        wait_until(LOADED_TIMEOUT, || machine_json(&local, &peer_id)
            .is_none_or(|row| row.get("route").is_none())),
        "the cut peer still has a route: {}",
        machines_json(&local)
    );
    let lost = origin.call("agent.screen", json!({ "target": reference }));
    assert_eq!(error_reason(&lost), "unavailable", "{lost}");
    assert!(alive(&worker.process));
    assert!(wait_for_screen_text(
        &peer,
        &worker.address,
        "❯ from before the cut"
    ));

    let _replacement_link = MachineLink::open(&local, "peer", &peer);
    wait_for_route(&local, &peer_id, &[&peer_id]);
    let recovered = inspect(&mut origin);
    assert_eq!(recovered["reference"], *reference);
    assert_eq!(recovered["address"], worker.address);
    assert_eq!(recovered["pid"], worker.pid);
    assert_eq!(process_identity(worker.pid), worker.process);
    assert_eq!(peer.lock_record("daemon"), Some(daemon));
    assert_eq!(peer.lock_record("keeper"), Some(keeper));
    assert!(
        local
            .run_facade_ok(&["screen", &worker.address])
            .contains("❯ from before the cut")
    );
    local.run_facade_ok(&["type", &worker.address, " and after", "--enter"]);
    assert!(wait_until(LOADED_TIMEOUT, || {
        peer.submitted_messages() == ["from before the cut and after"]
    }));
    assert!(alive(&decoy.process));
    assert!(local.submitted_messages().is_empty());
}

/// NET-4, STORE-2. A daemon killed while publishing a route recovers the whole previous
/// topology. Retrying the publication commits the new names, contact times and path together.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the test gate of debug builds")]
fn a_topology_publication_survives_a_daemon_crash_as_one_version() {
    let origin = TestHome::new("topology-origin");
    let old_hop = TestHome::new("topology-old");
    let next_hop = TestHome::new("topology-next");
    let leaf = TestHome::new("topology-leaf");
    install_machine_ssh(
        &[
            ("origin", &origin),
            ("old-hop", &old_hop),
            ("next-hop", &next_hop),
            ("leaf", &leaf),
        ],
        &test_binaries().facade,
    );
    name_machine(&origin, "origin");
    let old_hop_id = name_machine(&old_hop, "old-hop");
    let next_hop_id = name_machine(&next_hop, "quiet-hop");
    let leaf_id = name_machine(&leaf, "old-leaf");
    add_saved(&old_hop, "leaf", &leaf);
    add_saved(&origin, "old-hop", &old_hop);
    add_saved(&origin, "next-hop", &next_hop);

    let db_path = origin.path.join("framework/facade.db");
    let observe = |id: &str| -> Option<(String, String, Option<String>)> {
        use rusqlite::{Connection, OpenFlags, OptionalExtension};
        Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap()
            .query_row(
                "SELECT name, last_seen, route FROM known_machines
                 LEFT JOIN remembered_routes USING (machine_id) WHERE machine_id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .unwrap()
    };
    let snapshot = || [&old_hop_id, &next_hop_id, &leaf_id].map(|id| observe(id).unwrap());
    let old_path = json!([old_hop_id, leaf_id]).to_string();
    assert!(wait_until(LOADED_TIMEOUT, || {
        observe(&leaf_id).is_some_and(|(_, _, path)| path.as_ref() == Some(&old_path))
    }));
    origin.kill_home_processes();
    old_hop.kill_home_processes();
    let old = snapshot();

    // Make the route update spill uncommitted pages to the WAL before the test gate.
    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE spill (pages BLOB);
             CREATE TRIGGER spill_route_update AFTER UPDATE ON remembered_routes BEGIN
                INSERT INTO spill VALUES (zeroblob(4194304));
             END;",
        )
        .unwrap();
    assert!(wait_until(LOADED_TIMEOUT, || machine_json(
        &leaf,
        &old_hop_id
    )
    .is_none_or(|row| row.get("route").is_none())));
    name_machine(&leaf, "new-leaf");
    name_machine(&next_hop, "next-hop");
    add_saved(&next_hop, "leaf", &leaf);
    wait_for_route(&next_hop, &leaf_id, &[&leaf_id]);

    let gate = "before-topology-commit";
    origin.start_facade_with(&[("FACADE_TEST_GATES", gate)]);
    let _agent = origin.start_fake("kept-run");
    let daemon = origin.daemon_pid().unwrap();
    let wal = origin.path.join("framework/facade.db-wal");
    let wal_size = || std::fs::metadata(&wal).map_or(0, |file| file.len());
    let before = wal_size();
    // Connecting into the origin leaves its saved contact untouched until it publishes the table.
    let interrupted = MachineLink::open(&next_hop, "origin", &origin);
    origin.wait_for_gate(gate);
    assert!(
        wal_size() > before,
        "the route update did not spill to the WAL"
    );
    kill_process(daemon);
    drop(interrupted);
    let restarted = origin
        .wait_for_daemon_after(daemon, LOADED_TIMEOUT)
        .unwrap_or_else(|| panic!("daemon did not restart: {}", origin.keeper_log()));
    assert_eq!(snapshot(), old);

    let retry = MachineLink::open(&next_hop, "origin", &origin);
    let new_path = json!([next_hop_id, leaf_id]).to_string();
    assert!(wait_until(LOADED_TIMEOUT, || {
        observe(&leaf_id).is_some_and(|(_, _, path)| path.as_ref() == Some(&new_path))
    }));
    kill_process(restarted);
    drop(retry);
    origin
        .wait_for_daemon_after(restarted, LOADED_TIMEOUT)
        .unwrap_or_else(|| panic!("daemon did not restart: {}", origin.keeper_log()));
    let [offline, next, leaf] = snapshot();
    assert_eq!(offline, old[0]);
    assert_eq!((&*next.0, &*leaf.0), ("next-hop", "new-leaf"));
    assert_eq!(leaf.2, Some(new_path));
    assert_eq!(next.1, leaf.1);
    assert!(next.1 > old[1].1 && leaf.1 > old[2].1);
}

/// The authenticated route request opens the intermediate's saved hop before forwarding the call.
#[test]
fn ensure_route_reopens_the_intermediates_saved_hop() {
    let origin = TestHome::new("ensure-origin");
    let middle = TestHome::new("ensure-middle");
    let provider = TestHome::new("ensure-provider");
    install_machine_ssh(
        &[("middle", &middle), ("provider", &provider)],
        &test_binaries().facade,
    );
    let origin_id = name_machine(&origin, "origin");
    let middle_id = name_machine(&middle, "middle");
    let provider_id = name_machine(&provider, "provider");
    let worker = provider.start_fake("worker");
    let reference = json!({ "machine_id": provider_id, "agent_id": worker.id });
    let marker = "terminal kept behind the saved hop";
    provider.run_facade_ok(&["type", &worker.address, marker]);
    assert!(wait_for_screen_text(&provider, &worker.address, marker));
    add_saved(&middle, "provider", &provider);
    wait_for_route(&middle, &provider_id, &[&provider_id]);
    let saved = || {
        saved_ssh(
            &machine_json(&middle, &middle_id).unwrap(),
            &middle_id,
            &provider_id,
        )
    };
    let transport = saved()["transport"].clone();
    assert_eq!(transport["ssh_destination"], "provider");
    assert_eq!(transport["remote_home"], json!(provider.path));
    let bridge = ObservedMachineLink::open(&origin, &middle);
    wait_for_route(&origin, &provider_id, &[&middle_id, &provider_id]);

    let old = provider.kill_daemon();
    provider
        .wait_for_daemon_after(old, LOADED_TIMEOUT)
        .expect("the provider recovers its live agent");
    let no_route = |home: &TestHome| {
        machine_json(home, &provider_id).is_none_or(|row| row.get("route").is_none())
    };
    assert!(wait_until(LOADED_TIMEOUT, || no_route(&middle) && no_route(&origin)));
    assert_eq!(saved()["state"], "disconnected");
    assert_eq!(saved()["transport"], transport);
    assert_eq!(process_identity(worker.pid), worker.process);

    let hold = provider.folder().join("ssh-hold");
    std::fs::write(&hold, []).unwrap();
    let attempts = ssh_attempts(&provider);
    let serves = ssh_serves(&provider);
    let mut caller = connect(&origin);
    let denied = caller.call("internal.ensure_route", json!({ "wake": true }));
    assert_eq!(error_reason(&denied), "refused", "{denied}");
    assert_eq!(ssh_attempts(&provider), attempts);
    let screen_call = caller.send(
        "call",
        json!({ "op": "agent.screen", "args": { "target": reference } }),
    );
    let ensure = observed_frame(
        &bridge.from_front,
        "the authenticated route wake",
        |frame| {
            frame["method"] == "forward"
                && frame["params"]["params"]["op"] == "internal.ensure_route"
        },
    );
    let ensure_id = ensure["id"].as_u64().expect("a peer wake request");
    assert_eq!(
        ensure["params"]["route"],
        json!([middle_id, provider_id]),
        "{ensure}"
    );
    assert_eq!(
        ensure["params"]["caller"],
        json!({ "kind": "terminal", "machine_id": origin_id }),
        "{ensure}"
    );
    assert_eq!(
        ensure["params"]["params"]["args"],
        json!({ "wake": true }),
        "{ensure}"
    );
    assert!(wait_until(LOADED_TIMEOUT, || ssh_attempts(&provider) != attempts));
    assert_eq!(ssh_serves(&provider), serves);
    let dialing = wait_for_machine_state(&middle, &provider_id, "connecting");
    assert!(dialing.get("route").is_none(), "{dialing}");
    assert_eq!(saved()["state"], "disconnected");
    assert!(no_route(&middle) && no_route(&origin));
    assert!(
        caller
            .wait_for_response(screen_call, std::time::Duration::ZERO)
            .is_none(),
        "the exact call is still blocked by the saved hop"
    );

    std::fs::remove_file(hold).unwrap();
    let opened = observed_frame(
        &bridge.from_peer,
        "the correlated route-wake receipt",
        |frame| frame["id"] == ensure_id && frame.get("method").is_none(),
    );
    assert_eq!(
        opened,
        json!({ "jsonrpc": "2.0", "id": ensure_id, "result": {} })
    );
    assert_eq!(ssh_serves(&provider), format!("{serves}wake\n"));
    wait_for_route(&middle, &provider_id, &[&provider_id]);
    wait_for_route(&origin, &provider_id, &[&middle_id, &provider_id]);
    assert_eq!(saved()["transport"], transport);
    assert_eq!(saved()["state"], "connected");

    let forwarded = observed_frame(
        &bridge.from_front,
        "the call on the opened route",
        |frame| frame["method"] == "forward" && frame["params"]["params"]["op"] == "agent.screen",
    );
    assert_eq!(
        forwarded["params"]["route"],
        json!([middle_id, provider_id]),
        "{forwarded}"
    );
    assert_eq!(
        forwarded["params"]["params"]["args"]["target"], reference,
        "{forwarded}"
    );
    let forwarded_id = forwarded["id"].as_u64().expect("a peer call ID");
    let response = observed_frame(
        &bridge.from_peer,
        "the provider's screen response",
        |frame| frame["id"] == forwarded_id && frame.get("method").is_none(),
    );
    assert!(
        response["result"]["text"]
            .as_str()
            .is_some_and(|text| text.contains(marker)),
        "{response}"
    );
    let received = caller
        .wait_for_response(screen_call, LOADED_TIMEOUT)
        .expect("the caller's screen result");
    assert_eq!(received["id"], screen_call, "{received}");
    assert_eq!(
        received["result"]["text"], response["result"]["text"],
        "{received}"
    );
    assert_eq!(process_identity(worker.pid), worker.process);
    println!(
        "ensure-route {ensure_id} woke {provider_id} through {middle_id}; peer call {forwarded_id} read CLI {}",
        worker.pid
    );
}

fn remembered_paths(home: &TestHome) -> std::collections::BTreeMap<String, Vec<String>> {
    use rusqlite::{Connection, OpenFlags};
    let db = home.path.join("framework/facade.db");
    Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap()
        .prepare("SELECT machine_id, route FROM remembered_routes")
        .unwrap()
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap()
        .map(|row| {
            let (id, path) = row.unwrap();
            (id, serde_json::from_str::<Vec<String>>(&path).unwrap())
        })
        .collect()
}

/// NET-4. A peer that no longer knows a hop invalidates the remembered paths that need it.
#[test]
fn a_replaced_home_retires_only_its_broken_remembered_paths() {
    let origin = TestHome::new("stale-origin");
    let middle = TestHome::new("stale-middle");
    let previous = TestHome::new("stale-previous");
    let current = TestHome::new("stale-current");
    let behind = TestHome::new("stale-behind");
    install_machine_ssh(
        &[
            ("origin", &origin),
            ("middle", &middle),
            ("previous", &previous),
            ("current", &current),
            ("behind", &behind),
        ],
        &test_binaries().facade,
    );
    name_machine(&origin, "origin");
    let middle_id = name_machine(&middle, "middle");
    let previous_id = name_machine(&previous, "workbench");
    let current_id = name_machine(&current, "workbench");
    let behind_id = name_machine(&behind, "behind");
    assert_ne!(previous_id, current_id);
    let worker = current.start_fake("current-worker");
    add_saved(&previous, "behind", &behind);
    add_saved(&middle, "previous", &previous);
    add_saved(&middle, "current", &current);
    let bridge = ObservedMachineLink::handoff(
        &origin,
        &middle,
        json!({
            "kind": "saved",
            "transport": { "kind": "ssh", "ssh_destination": "middle", "remote_home": middle.path },
            "expected_machine_id": middle_id,
        }),
        None,
        None,
        None,
    );
    wait_for_route(&origin, &behind_id, &[&middle_id, &previous_id, &behind_id]);
    wait_for_route(&origin, &current_id, &[&middle_id, &current_id]);
    let routes = || remembered_paths(&origin);
    let original_paths = std::collections::BTreeMap::from([
        (
            previous_id.clone(),
            vec![middle_id.clone(), previous_id.clone()],
        ),
        (
            behind_id.clone(),
            vec![middle_id.clone(), previous_id.clone(), behind_id.clone()],
        ),
        (
            current_id.clone(),
            vec![middle_id.clone(), current_id.clone()],
        ),
    ]);
    assert!(wait_until(LOADED_TIMEOUT, || routes() == original_paths));

    let previous_selector = previous_id.replace('-', "");
    previous.kill_home_processes();
    assert!(previous.hello_result().is_none());
    assert!(wait_until(LOADED_TIMEOUT, || machine_json(
        &origin,
        &previous_id
    )
    .is_some_and(|row| row.get("route").is_none())));
    let slept = origin.run_facade(&["list"]);
    assert!(slept.status.success(), "{}", stderr(&slept));
    assert!(
        !stderr(&slept).contains("has no saved connection"),
        "{}",
        stderr(&slept)
    );
    assert!(previous.hello_result().is_none());
    assert_eq!(routes(), original_paths);
    origin.run_facade_ok(&["list", "--machine", &previous_selector]);
    assert!(previous.hello_result().is_some());
    wait_for_route(&origin, &previous_id, &[&middle_id, &previous_id]);
    println!("same-name sleeping peer was probed without starting and then woke by its saved path");

    middle.run_facade_ok(&["machine", "remove", &previous_selector]);
    previous.kill_home_processes();
    assert!(wait_until(LOADED_TIMEOUT, || {
        let roster = machines_json(&origin);
        machine_in(&roster, &previous_id).is_none() && machine_in(&roster, &behind_id).is_none()
    }));
    let roster = Table::parse(&origin.run_facade_ok(&["machine", "list"]));
    let current_row = roster
        .row("Name", "workbench")
        .expect("the replacement machine");
    assert_eq!(roster.cell(current_row, "ID"), &current_id[..8]);
    assert!(roster.row("Name", "behind").is_none());
    while bridge.from_front.try_recv().is_ok() {}
    let mut warnings = Vec::new();
    for operation in ["list", "list", "list", "status"] {
        let output = origin.run_facade(&[operation]);
        assert!(output.status.success(), "{}", stderr(&output));
        if operation == "list" {
            assert!(
                stdout(&output).contains("current-worker"),
                "{}",
                stdout(&output)
            );
        } else {
            assert!(stdout(&output).contains("workbench"), "{}", stdout(&output));
        }
        let report = format!("{}\n{}", stdout(&output), stderr(&output));
        warnings.push(
            report
                .lines()
                .filter(|line| {
                    line.contains("Could not get results from machine")
                        || line.contains("Could not list CLIs")
                })
                .count(),
        );
    }
    let mut probes = [0, 0];
    for ObservedFrame { body: frame, .. } in bridge.from_front.try_iter() {
        if forwards_call(&frame, "internal.ensure_route") {
            let target = frame["params"]["route"]
                .as_array()
                .and_then(|route| route.last());
            for (index, id) in [&previous_id, &behind_id].into_iter().enumerate() {
                if target.is_some_and(|target| target == id) {
                    probes[index] += 1;
                }
            }
        }
    }
    println!("obsolete-target probes {probes:?}, machine warnings by query {warnings:?}");
    assert_eq!(probes, [0, 0]);
    assert_eq!(warnings, [0, 0, 0, 0]);
    let live_path = std::collections::BTreeMap::from([(
        current_id.clone(),
        vec![middle_id.clone(), current_id.clone()],
    )]);
    assert!(wait_until(LOADED_TIMEOUT, || routes() == live_path));
    let inspected = connect(&origin).call_ok(
        "agent.inspect",
        json!({ "target": format!("{}@workbench", worker.id) }),
    );
    assert_eq!(inspected["agent"]["reference"]["machine_id"], current_id);

    // With the first hop and target both asleep, the remaining remembered path is the way in.
    drop(bridge);
    origin.kill_home_processes();
    middle.kill_home_processes();
    current.kill_home_processes();
    assert_eq!(routes(), live_path);
    assert!(middle.hello_result().is_none() && current.hello_result().is_none());
    origin.run_facade_ok(&["list", "--machine", &current_id.replace('-', "")]);
    wait_for_route(&origin, &current_id, &[&middle_id, &current_id]);
    assert!(middle.hello_result().is_some() && current.hello_result().is_some());
    assert_eq!(routes(), live_path);
}

/// NET-4, STORE-2. A real older writer keeps both paths until the upgraded reader sees the proof.
#[cfg(all(unix, debug_assertions))]
#[test]
#[ignore = "requires the released 0.0.3 Facade programs beside FACADE_TEST_RELEASE_003"]
fn an_upgraded_home_retires_a_replaced_hop_from_a_released_store() {
    let release = std::path::PathBuf::from(
        std::env::var_os("FACADE_TEST_RELEASE_003").expect("the released Framework CLI"),
    );
    assert!(release.is_absolute() && release.is_file(), "{release:?}");
    let source = TestHome::new("upgrade-stale-source");
    let upgraded = TestHome::new("upgrade-stale-current");
    let middle = TestHome::new("upgrade-stale-middle");
    let previous = TestHome::new("upgrade-stale-previous");
    let current = TestHome::new("upgrade-stale-workbench");
    let behind = TestHome::new("upgrade-stale-behind");
    let peers: [(&str, &TestHome, &Path); 4] = [
        ("middle", &middle, &release),
        ("previous", &previous, &release),
        ("current", &current, &release),
        ("behind", &behind, &release),
    ];
    let mut writer = peers.to_vec();
    writer.push(("origin", &source, &release));
    install_machine_ssh_with_programs(&writer);
    let rename = |home: &TestHome, name: &str| {
        run_using_ok(home, &release, &["machine", "list"]);
        let hello = home.hello_result().unwrap();
        let id = hello["machine_id"].as_str().unwrap().to_owned();
        run_using_ok(
            home,
            &release,
            &["machine", "rename", &id.replace('-', ""), name],
        );
        id
    };
    let source_id = rename(&source, "origin");
    let middle_id = rename(&middle, "middle");
    let previous_id = rename(&previous, "workbench");
    let current_id = rename(&current, "workbench");
    let behind_id = rename(&behind, "behind");
    let add = |from: &TestHome, destination: &str, to: &TestHome| {
        run_using_ok(
            from,
            &release,
            &[
                "machine",
                "add",
                "--home",
                to.path.to_str().unwrap(),
                destination,
            ],
        );
    };
    let kept = vec![middle_id.clone(), current_id.clone()];
    let before = std::collections::BTreeMap::from([
        (
            previous_id.clone(),
            vec![middle_id.clone(), previous_id.clone()],
        ),
        (
            behind_id.clone(),
            vec![middle_id.clone(), previous_id.clone(), behind_id.clone()],
        ),
        (current_id.clone(), kept.clone()),
    ]);
    add(&previous, "behind", &behind);
    add(&middle, "previous", &previous);
    add(&middle, "current", &current);
    add(&source, "middle", &middle);
    assert!(wait_until(LOADED_TIMEOUT, || remembered_paths(&source) == before));
    let release_build = source.hello_result().unwrap()["build"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(release_build.starts_with("0.0.3+framework.") && !release_build.ends_with(".dev"));

    run_using_ok(
        &middle,
        &release,
        &["machine", "remove", &previous_id.replace('-', "")],
    );
    previous.kill_home_processes();
    assert!(wait_until(LOADED_TIMEOUT, || {
        let roster = run_using_ok(&source, &release, &["machine", "list"]);
        !roster.contains(&previous_id[..8]) && !roster.contains(&behind_id[..8])
    }));
    let mut before_warnings = Vec::new();
    for operation in ["list", "list", "list", "status"] {
        let report = run_using(&source, &release, &[operation]);
        assert!(report.status.success(), "{}", stderr(&report));
        let output = format!("{}\n{}", stdout(&report), stderr(&report));
        let warnings: Vec<_> = output
            .lines()
            .filter(|line| {
                line.contains("Could not get results from machine")
                    || line.contains("Could not list CLIs")
            })
            .collect();
        assert_eq!(warnings.len(), 2, "{output}");
        assert!(
            warnings
                .iter()
                .all(|line| line.contains("no saved connection")),
            "{warnings:?}"
        );
        before_warnings.push(warnings.len());
    }
    println!("released missing-connection warnings by query {before_warnings:?}");
    assert_eq!(before_warnings, [2, 2, 2, 2]);
    assert_eq!(remembered_paths(&source), before);
    for home in [&source, &middle, &current, &behind] {
        home.kill_home_processes();
    }
    let built = test_binaries();
    let folder = upgraded.folder().join("candidate-build");
    std::fs::create_dir(&folder).unwrap();
    let rebuilt = folder.join("facade");
    copy_executable(&built.facade, &rebuilt);
    install_program(&folder, "facade-mcp", &built.mcp);
    // The workspace keeps the released version until packaging. Use a newer build ID so the
    // upgraded reader can wake an older installed peer.
    let candidate_build = "0.0.4+framework.1.feed";
    std::fs::write(
        folder.join(format!("facade{}", facade_base::TEST_BUILD_SUFFIX)),
        candidate_build,
    )
    .unwrap();
    let mut reader = peers.to_vec();
    reader.push(("origin", &upgraded, &rebuilt));
    install_machine_ssh_with_programs(&reader);
    let from = source.path.join("framework");
    let to = upgraded.path.join("framework");
    std::fs::create_dir_all(&to).unwrap();
    for file in ["facade.db", "facade.db-wal"] {
        if from.join(file).is_file() {
            std::fs::copy(from.join(file), to.join(file)).unwrap();
        }
    }
    // The reader starts with the real released database and a cold first hop.
    assert_eq!(remembered_paths(&upgraded), before);
    run_using_ok(&upgraded, &rebuilt, &["machine", "list"]);
    assert_eq!(remembered_paths(&upgraded), before);
    assert!(middle.hello_result().is_none() && current.hello_result().is_none());
    let status = run_using(&upgraded, &rebuilt, &["status"]);
    let output = format!("{}\n{}", stdout(&status), stderr(&status));
    assert!(
        status.status.success() && output.contains("workbench"),
        "{output}"
    );
    assert!(!output.contains("Could not list CLIs"), "{output}");
    let hello = upgraded.hello_result().unwrap();
    assert_eq!(hello["machine_id"], source_id);
    assert_eq!(hello["build"], candidate_build);
    let remaining = std::collections::BTreeMap::from([(current_id.clone(), kept)]);
    assert!(wait_until(LOADED_TIMEOUT, || remembered_paths(&upgraded) == remaining));
    wait_for_route(&upgraded, &current_id, &[&middle_id, &current_id]);
    assert!(middle.hello_result().is_some() && current.hello_result().is_some());
    let roster = machines_json(&upgraded);
    assert!(
        machine_in(&roster, &previous_id).is_none() && machine_in(&roster, &behind_id).is_none()
    );
    run_using_ok(
        &upgraded,
        &rebuilt,
        &["list", "--machine", &current_id.replace('-', "")],
    );
    println!("store from {release_build}: two obsolete paths retired, one cold wake retained");
}

#[test]
fn shell_receives_a_linked_reply_from_a_managed_agent_across_machines() {
    let origin = TestHome::new("shell-send-origin");
    let peer = TestHome::new("shell-send-peer");
    let programs = test_binaries();
    let origin_id = name_machine(&origin, "origin");
    let peer_id = name_machine(&peer, "peer");
    let worker = peer.start_named_fake("worker", &[]);
    let bridge = ObservedMachineLink::open(&origin, &peer);
    wait_for_route(&origin, &peer_id, &[&peer_id]);
    wait_for_route(&peer, &origin_id, &[&origin_id]);
    let mut receiver = McpTestClient::open_configured(&peer, &worker.id);

    let request = "Inspect the build\n  on the peer.";
    let target = format!("{}@peer", worker.id);
    let mut shell = origin
        .command(&programs.facade)
        .args(["send", &target, request, "-r"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let forwarded = observed_frame(&bridge.from_front, "the original Shell send", |frame| {
        frame["method"] == "forward" && frame["params"]["params"]["op"] == "agent.send"
    });
    assert_eq!(
        forwarded["params"]["route"],
        json!([peer_id]),
        "{forwarded}"
    );
    let args = &forwarded["params"]["params"]["args"];
    let recipient = json!({ "machine_id": peer_id, "agent_id": worker.id });
    assert_eq!(args["to"], recipient, "{forwarded}");
    assert_eq!(args["wait_for"], "result", "{forwarded}");
    assert_eq!(args["text"], request, "{forwarded}");
    let request_id = args["request_id"].as_str().expect("the Shell request ID");
    assert!(!request_id.is_empty());

    assert!(
        wait_until(secs(10), || !peer.submitted_messages().is_empty()),
        "{}",
        peer.daemon_log()
    );
    assert_eq!(
        peer.submitted_messages(),
        [format!(
            "📨 Message m1 from command line (c1@peer)\n{request} "
        )]
    );
    // The fake CLI records the submission before the empty frame reaches the daemon.
    let mut inbox = Value::Null;
    assert!(
        wait_until(secs(10), || {
            inbox = receiver.call("read_messages", json!({"last": 1}));
            inbox["status"] != "success" || inbox["data"]["messages"] != json!([])
        }),
        "the submitted request did not become readable: {inbox}"
    );
    assert_eq!(inbox["status"], "success", "{inbox}");
    let original = &inbox["data"]["messages"][0];
    assert_eq!(original["from"], "c1@peer", "{inbox}");
    assert_eq!(original["id"], "m1", "{inbox}");
    assert_eq!(original["text"], request, "{inbox}");

    let reply = "Vérifié ✓\nBuild passed";
    let sent = receiver.call(
        "send_message",
        json!({
            "to": original["from"], "reply_to": original["id"], "text": reply,
        }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    assert_eq!(sent["data"]["delivery"], "returned_to_request", "{sent}");
    let (returned_number, _) = sent["data"]["id"]
        .as_str()
        .and_then(|id| id.split_once('@'))
        .expect("a full reply address");
    assert_ne!(original["id"], returned_number, "{sent}");
    let forwarded = observed_frame(&bridge.from_peer, "the linked command reply", |frame| {
        frame["method"] == "forward" && frame["params"]["params"]["op"] == "internal.command_reply"
    });
    let params = &forwarded["params"];
    assert_eq!(params["route"], json!([origin_id]), "{forwarded}");
    assert_eq!(params["caller"]["kind"], "agent", "{forwarded}");
    assert_eq!(params["caller"]["agent"], recipient, "{forwarded}");
    assert_eq!(
        params["params"]["args"],
        json!({
            "request_id": request_id,
            "original": { "machine_id": peer_id, "message_id": original["id"] },
            "reply": {
                "reference": { "machine_id": peer_id, "message_id": returned_number },
                "text": reply,
            },
        }),
        "{forwarded}"
    );
    let reply_id = forwarded["id"].as_u64().expect("the peer call ID");
    let receipt = observed_frame(&bridge.from_front, "the accepted command reply", |frame| {
        frame["id"] == reply_id && frame.get("method").is_none()
    });
    assert_eq!(
        receipt,
        json!({ "jsonrpc": "2.0", "id": reply_id, "result": {} })
    );

    if !wait_until(secs(10), || shell.try_wait().unwrap().is_some()) {
        let _ = shell.kill();
    }
    let output = shell.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(output.stderr.is_empty(), "{}", stderr(&output));
    assert_eq!(output.stdout, format!("{reply}\n").as_bytes());
    assert!(origin.submitted_messages().is_empty());
}

#[test]
#[ignore = "requires a pre-change Framework CLI and relay in FACADE_TEST_FRAMEWORK_PEER"]
fn shell_command_reply_addresses_work_between_old_and_new_daemons() {
    let earlier = std::path::PathBuf::from(
        std::env::var_os("FACADE_TEST_FRAMEWORK_PEER").expect("the earlier Framework CLI"),
    );
    let current = &test_binaries().facade;
    assert!(earlier.is_absolute() && earlier.is_file() && &earlier != current);

    for (caller, holder, prefix) in [
        (earlier.as_path(), current.as_path(), "c"),
        (current.as_path(), earlier.as_path(), "#c"),
    ] {
        let origin = TestHome::new("old-new-command-origin");
        let peer = TestHome::new("old-new-command-peer");
        let start = |home: &TestHome, program: &Path, name: &str| {
            run_using_ok(home, program, &["machine", "list"]);
            let hello = home.hello_result().expect("the selected daemon");
            assert_eq!(hello["api_version"], 1, "{hello}");
            let id = hello["machine_id"].as_str().unwrap().to_owned();
            run_using_ok(home, program, &["machine", "rename", &id, name]);
            (id, hello["build"].clone())
        };
        let (origin_id, origin_build) = start(&origin, caller, "origin");
        let (peer_id, peer_build) = start(&peer, holder, "peer");
        assert_ne!(origin_build, peer_build);
        let mut guest = McpTestClient::spawn(
            &peer,
            peer.command(
                holder.with_file_name(format!("facade-mcp{}", std::env::consts::EXE_SUFFIX)),
            ),
        );
        let listed = guest.call("list_agents", json!({}));
        let id = listed["data"]["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|agent| agent["type"] == "guest")
            .and_then(|agent| agent["id"].as_str())
            .expect("the peer Guest");
        let _bridge = ObservedMachineLink::open(&origin, &peer);
        wait_for_route(&origin, &peer_id, &[&peer_id]);
        wait_for_route(&peer, &origin_id, &[&origin_id]);

        let mut shell = origin
            .command(caller)
            .args(["send", id, "Reply across builds.", "-r"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let inbox = guest.call("read_messages", json!({"timeout_seconds": 10}));
        let original = &inbox["data"]["messages"][0];
        assert_eq!(original["from"], format!("{prefix}1@peer"), "{inbox}");
        let answer = guest.call(
            "send_message",
            json!({"to": original["from"], "reply_to": original["id"], "text": "Mixed-build reply."}),
        );
        assert_eq!(
            answer["data"]["delivery"], "returned_to_request",
            "{answer}"
        );
        if !wait_until(secs(10), || shell.try_wait().unwrap().is_some()) {
            let _ = shell.kill();
        }
        let output = shell.wait_with_output().unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        // An earlier Shell writes the reply without a final line break.
        let line_break = if caller == current.as_path() {
            "\n"
        } else {
            ""
        };
        assert_eq!(stdout(&output), format!("Mixed-build reply.{line_break}"));
        assert_eq!(origin.hello_result().unwrap()["build"], origin_build);
        assert_eq!(peer.hello_result().unwrap()["build"], peer_build);
        println!("v1 {origin_build} over {peer_build} via {prefix}1@peer");
    }
}

/// The editor selects the remote run by its roster reference, even when both runs have one number.
#[test]
fn the_editor_selects_the_remote_agent_by_its_roster_reference() {
    let local = TestHome::new("machine-window");
    let remote = TestHome::new("machine-window-peer");
    install_machine_ssh(
        &[("local", &local), ("remote", &remote)],
        &test_binaries().facade,
    );
    let local_id = name_machine(&local, "local");
    let remote_id = name_machine(&remote, "remote");
    let caller = local.start_named_fake("caller", &[]);
    let teller = remote.start_named_fake("teller", &[]);
    assert_eq!(caller.id, teller.id);
    let _link = MachineLink::open(&local, "remote", &remote);
    wait_for_route(&local, &remote_id, &[&remote_id]);
    let mut editor = DaemonTestClient::open(&local);
    let hello = editor.hello("ide", DAEMON_API_VERSIONS, json!({}));
    assert_eq!(hello["result"]["machine_id"], local_id, "{hello}");
    assert!(hello["result"].get("window").is_none(), "{hello}");
    let roster = editor.call("agent.list", json!({}));
    let agents = roster["result"]["agents"].as_array().unwrap();
    assert_eq!(agents.len(), 2, "{roster}");
    let row = agents
        .iter()
        .find(|row| row["reference"]["machine_id"] == remote_id)
        .unwrap();
    assert_eq!(row["reference"]["agent_id"], teller.id);
    assert_eq!(row["address"], format!("{}@remote", teller.id));
    let inspected = editor.call("agent.inspect", json!({ "target": row["reference"] }));
    assert_eq!(
        inspected["result"]["agent"]["address"], row["address"],
        "{inspected}"
    );
    assert_eq!(
        inspected["result"]["agent"]["pid"], teller.pid,
        "{inspected}"
    );
    assert!(
        inspected["result"]["agent"].get("windows").is_none(),
        "{inspected}"
    );

    let adopt = editor.call("agent.adopt", json!({ "target": row["reference"] }));
    assert_eq!(error_reason(&adopt), "invalid_argument", "{adopt}");
    let mut mcp = McpTestClient::open_configured(&local, &caller.id);
    let listed = mcp.call("list_agents", json!({}));
    assert_eq!(listed["status"], "success", "{listed}");
    assert!(listed["data"].get("windows").is_none(), "{listed}");
    let human = mcp.call(
        "send_message",
        json!({ "to": "#human", "text": "obsolete destination" }),
    );
    assert_eq!(human["status"], "failure", "{human}");
    assert_eq!(human["reason"], "not_found", "{human}");
    let refused = mcp.call(
        "start_agent",
        json!({
            "name": "wrong-source", "cli": "fake", "machine": "remote",
            "folder": remote.project, "location_source_window": "desk",
        }),
    );
    assert_eq!(refused["status"], "failure", "{refused}");
    assert_eq!(refused["reason"], "invalid_argument", "{refused}");
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("location_source_window"),
        "{refused}"
    );
    assert!(local.listed_agent("wrong-source").is_none());
    assert!(remote.listed_agent("wrong-source").is_none());
}

/// A direct saved route supersedes two hops. The roster keeps saved login details as the route
/// changes, and an offline machine does not block a lookup among the reachable machines.
#[test]
fn three_machines_switch_routes_and_keep_saved_ssh_diagnostics() {
    let first = TestHome::new("route-first");
    let middle = TestHome::new("route-middle");
    let third = TestHome::new("route-third");
    let duplicate = TestHome::new("route-duplicate");
    install_machine_ssh(
        &[
            ("first", &first),
            ("middle", &middle),
            ("third", &third),
            ("duplicate", &duplicate),
        ],
        &test_binaries().facade,
    );
    let first_id = name_machine(&first, "first");
    let middle_id = name_machine(&middle, "middle");
    let third_id = name_machine(&third, "third");
    let _left = MachineLink::open(&first, "middle", &middle);
    let right = MachineLink::open(&middle, "third", &third);
    wait_for_route(&first, &third_id, &[&middle_id, &third_id]);

    let distant = third.start_named_fake("lookout", &[]);
    let target = format!("{}@{}", distant.id, third_id.replace('-', ""));
    third.run_facade_ok(&["type", &distant.id, "through the middle", "--enter"]);
    assert!(wait_for_screen_text(
        &third,
        &distant.address,
        "through the middle"
    ));
    assert!(
        first
            .run_facade_ok(&["screen", "lookout"])
            .contains("through the middle")
    );

    let nearby = first.start_named_fake("lookout", &[]);
    // Both machines have an a1 and first reaches third: the address names the nearby one alone.
    assert!(wait_for_screen_text(&first, &nearby.address, "❯"));
    let refused = connect(&first).call("agent.screen", json!({ "target": "lookout" }));
    assert_eq!(error_reason(&refused), "ambiguous_reference", "{refused}");
    let candidates = refused["error"]["data"]["details"]["candidates"]
        .as_array()
        .unwrap();
    assert!(
        candidates.contains(&json!(format!("{}@first", nearby.id))),
        "{refused}"
    );
    assert!(
        candidates.contains(&json!(format!("{}@third", distant.id))),
        "{refused}"
    );
    first.run_facade_ok(&["rename", &nearby.address, "other"]);

    let home = third.path.to_str().unwrap();
    let add = ["machine", "add", "--home", home, "-p", "2222", "third"];
    first.run_facade_ok(&add);
    wait_for_route(&first, &third_id, &[&third_id]);
    let listed = first.run_facade_ok(&["machine", "list"]);
    let table = Table::parse(&listed);
    assert_eq!(
        table.header,
        ["Name", "ID", "State", "Version", "Route", "Saved"]
    );
    let row = table.row("Name", "third").expect("direct machine row");
    assert_eq!(table.cell(row, "ID"), &third_id[..8]);
    assert_eq!(table.cell(row, "State"), "Online");
    assert_eq!(table.cell(row, "Route"), "Direct");
    assert_eq!(table.cell(row, "Saved"), "Yes");
    let connected = machine_json(&first, &third_id).unwrap();
    assert_eq!(connected["state"], "online");
    assert_eq!(connected["route"], json!([third_id]));
    assert!(connected.get("unreachable").is_none(), "{connected}");
    let ssh = saved_ssh(
        &machine_json(&first, &first_id).unwrap(),
        &first_id,
        &third_id,
    );
    assert_eq!(ssh["state"], "connected");
    assert_eq!(ssh["transport"]["ssh_destination"], "third");
    assert_eq!(ssh["transport"]["ssh_args"], json!(["-p", "2222", "third"]));
    assert_eq!(ssh["transport"]["remote_home"], home);
    let last_seen = connected["last_seen"]
        .as_str()
        .expect("a timestamp of the first connection");
    first.run_facade_ok(&["machine", "rename", "third", "lookout-host"]);
    assert!(wait_until(secs(10), || machine_json(&middle, &third_id)
        .is_some_and(|machine| machine["name"] == "lookout-host")));

    name_machine(&duplicate, "duplicate");
    duplicate.kill_home_processes();
    rusqlite::Connection::open(duplicate.path.join("framework/facade.db"))
        .unwrap()
        .execute("UPDATE machine SET machine_id = ?1", [&third_id])
        .unwrap();
    let conflict = first.run_facade(&[
        "machine",
        "connect",
        "--home",
        duplicate.path.to_str().unwrap(),
        "duplicate",
    ]);
    assert!(!conflict.status.success(), "{conflict:?}");
    assert!(
        stderr(&conflict).contains("Two running machines have the same ID")
            && stderr(&conflict).contains("SSH duplicate"),
        "{}",
        stderr(&conflict)
    );
    wait_for_route(&first, &third_id, &[&third_id]);

    first.run_facade_ok(&["machine", "remove", "lookout-host"]);
    wait_for_route(&first, &third_id, &[&middle_id, &third_id]);
    assert!(
        first
            .run_facade_ok(&["screen", &target])
            .contains("through the middle")
    );

    first.run_facade_ok(&add);
    let hold = third.folder().join("ssh-hold");
    std::fs::write(&hold, []).unwrap();
    drop(right);
    third.kill_home_processes();
    assert!(wait_until(LOADED_TIMEOUT, || {
        machine_json(&first, &third_id).is_some_and(|row| row.get("route").is_none())
    }));
    std::thread::scope(|scope| {
        let probe = scope.spawn(|| first.run_facade(&["list"]));
        let connecting = wait_until(secs(15), || {
            machine_json(&first, &third_id).is_some_and(|row| row["state"] == "connecting")
        });
        let listed = connect(&first).call_ok("agent.list", json!({ "scope": { "kind": "local" } }));
        let pending = machine_json(&first, &third_id).unwrap();
        std::fs::write(third.folder().join("ssh-offline"), []).unwrap();
        std::fs::remove_file(hold).unwrap();
        let probe = probe.join().unwrap();
        assert!(
            connecting,
            "the reachable list did not start an SSH attempt"
        );
        assert_eq!(pending["state"], "connecting", "{pending}");
        assert!(machine_in(&listed, &third_id).is_none(), "{listed}");
        assert!(
            listed["agents"]
                .as_array()
                .unwrap()
                .iter()
                .any(|agent| agent["name"] == "other"),
            "{listed}"
        );
        assert!(probe.status.success(), "{}", stderr(&probe));
    });
    let disconnected = wait_for_machine_state(&first, &third_id, "unreachable");
    assert!(disconnected.get("unreachable").is_none(), "{disconnected}");
    assert!(disconnected.get("route").is_none(), "{disconnected}");
    let direct = saved_ssh(
        &machine_json(&first, &first_id).unwrap(),
        &first_id,
        &third_id,
    );
    assert_eq!(direct["state"], "disconnected", "{disconnected}");
    assert_eq!(direct["transport"], ssh["transport"]);
    assert!(
        disconnected["last_seen"].as_str().unwrap() >= last_seen,
        "{disconnected}"
    );
    // NET-15. The unavailable query and offline roster report the same saved SSH failure.
    let diagnostic = disconnected["ssh_error"].as_str().unwrap();
    assert_eq!(
        diagnostic,
        "Could not connect to lookout-host at third: the connection was refused. \
         If its address changed, run 'facade machine add' again with the new address.",
    );
    let failed = first.run_facade(&["list", "--machine", &third_id]);
    assert_eq!(failed.status.code(), Some(1), "{}", stderr(&failed));
    assert!(stderr(&failed).contains(diagnostic), "{}", stderr(&failed));
    let roster = first.run_facade(&["machine", "list"]);
    assert!(roster.status.success(), "{}", stderr(&roster));
    assert!(stderr(&roster).contains(diagnostic), "{}", stderr(&roster));

    std::fs::write(third.folder().join("ssh-needs-login"), []).unwrap();
    first.run_facade_ok(&["list"]);
    let needs_login = wait_for_machine_state(&first, &third_id, "ssh_interaction_required");
    let direct = saved_ssh(
        &machine_json(&first, &first_id).unwrap(),
        &first_id,
        &third_id,
    );
    assert_eq!(direct["state"], "ssh_interaction_required");
    assert_eq!(direct["transport"], ssh["transport"]);
    let repair = &direct["ssh_interaction"];
    assert_eq!(repair["command"], json!(["facade", "machine", "add"]));
    assert_eq!(repair["message"], "SSH authentication failed.");
    assert_eq!(
        needs_login["ssh_error"],
        "Could not connect to lookout-host at third: SSH authentication failed. \
         Run 'facade machine add' again with the same address and SSH options. \
         If you used '--home' the first time, use it again.",
    );
    assert!(needs_login.get("route").is_none(), "{needs_login}");
    let denied = first.run_facade(&add);
    assert_eq!(denied.status.code(), Some(1), "{}", stderr(&denied));
    assert!(denied.stdout.is_empty(), "{}", stdout(&denied));
    assert!(
        stderr(&denied)
            .contains("Could not connect to third over SSH: Permission denied (publickey).")
            && stderr(&denied).contains("to check SSH access, then try again."),
        "{}",
        stderr(&denied)
    );

    let listed = first.agent_list();
    let offline = machine_in(&listed, &third_id).unwrap();
    assert_eq!(offline["state"], "ssh_interaction_required");
    let mut mcp = McpTestClient::open(&first, &nearby.id);
    let listed = mcp.call("list_agents", json!({}));
    let mcp_offline = listed["data"]["machines"]
        .as_array()
        .unwrap_or_else(|| panic!("{listed}"))
        .iter()
        .find(|machine| machine["machine_id"] == third_id)
        .unwrap();
    assert_eq!(mcp_offline["state"], offline["state"], "{listed}");
    assert_eq!(
        mcp_offline["error"], "SSH authentication failed.",
        "{listed}"
    );
    assert_eq!(
        mcp_offline["ssh_error"], "SSH authentication failed.",
        "{listed}"
    );

    let refused = connect(&first).call("agent.screen", json!({ "target": target }));
    assert_eq!(
        error_reason(&refused),
        "ssh_interaction_required",
        "{refused}"
    );
    assert_eq!(refused["error"]["data"]["details"], *repair, "{refused}");
    assert!(
        connect(&first).call("agent.screen", json!({ "target": "other" }))["result"].is_object(),
        "the offline saved peer does not block a unique reachable agent"
    );
    // The other machine refuses this login now, so the removal says its key stays there.
    let removed = first.run_facade(&["machine", "remove", "lookout-host"]);
    assert_eq!(removed.status.code(), Some(1), "{}", stderr(&removed));
    assert_eq!(
        stdout(&removed),
        "Removed the saved connection to lookout-host.\n"
    );
    assert!(
        connect(&first).call("agent.screen", json!({ "target": "other" }))["result"].is_object()
    );
}

/// Whether any process in `home` serves a machine session.
fn serves_a_session(home: &TestHome) -> bool {
    home.processes()
        .into_iter()
        .any(|pid| command_line_of(pid).contains("machine serve"))
}

/// Waits until neither machine serves a session, so the next message must open one.
fn wait_for_idle_close(machines: &OnDemand) {
    assert!(
        wait_until(secs(60), || !serves_a_session(&machines.a)
            && !serves_a_session(&machines.b)),
        "a session stayed open: {}\n{}",
        machines.b.daemon_log(),
        machines.a.daemon_log()
    );
}

/// Lets devbox start the fake CLI for an agent on laptop.
fn configure_remote_fake(home: &TestHome) {
    std::fs::write(
        home.path.join("facade.json"),
        json!({ "clis": { "fake": { "command": test_binaries().fakecli, "env": {
            "FAKECLI_STATUS": "1", "FAKECLI_LOG": home.fake_log,
        } } } })
        .to_string(),
    )
    .unwrap();
}

/// A creator on laptop starts `name` on devbox and gets its reference once the child is idle.
fn start_remote_child(caller: &mut McpTestClient, machines: &OnDemand, name: &str) -> Value {
    let started = caller.call(
        "start_agent",
        json!({ "cli": "fake", "name": name, "machine": machines.a_id, "folder": machines.a.project }),
    );
    assert_eq!(started["status"], "success", "{started}");
    let (agent, _) = started["data"]["id"]
        .as_str()
        .and_then(|id| id.split_once('@'))
        .expect("the child's address");
    let child = json!({ "machine_id": machines.a_id, "agent_id": agent });
    let mut person = connect(&machines.a);
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            person.call_ok("agent.inspect", json!({ "target": child }))["agent"]["state"] == "idle"
        }),
        "the child did not become ready: {}",
        machines.a.daemon_log()
    );
    child
}

fn submit_to(home: &TestHome, agent: &Value, text: &str) {
    connect(home).call_ok(
        "agent.type",
        json!({ "target": agent, "input": { "kind": "text", "text": text, "enter": true } }),
    );
}

fn block_for_permission(home: &TestHome, agent: &Value) {
    submit_to(home, agent, "/fake block permission May I run it?");
}

fn facade_notices(caller: &mut McpTestClient) -> Vec<String> {
    let read = caller.call("read_messages", json!({ "last": 10 }));
    assert_eq!(read["status"], "success", "{read}");
    read["data"]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["from"] == "facade")
        .map(|row| row["text"].as_str().unwrap_or_default().to_owned())
        .collect()
}

/// With connections saved both ways, notices sent after the idle session closed open a new one,
/// as a send does, and arrive.
#[test]
fn background_notices_open_a_saved_connection_after_the_idle_close() {
    let machines = OnDemand::open("notice-dial");
    add_saved(&machines.a, "laptop", &machines.b);
    configure_remote_fake(&machines.a);
    let creator = machines.b.start_fake("creator");
    let mut caller = McpTestClient::open_configured(&machines.b, &creator.id);
    let child = start_remote_child(&mut caller, &machines, "child");
    let leaver = start_remote_child(&mut caller, &machines, "leaver");
    wait_for_idle_close(&machines);

    block_for_permission(&machines.a, &child);
    let mut notices = Vec::new();
    assert!(
        wait_until(secs(30) + LOADED_TIMEOUT, || {
            notices = facade_notices(&mut caller);
            notices
                .iter()
                .any(|text| text.contains("waits for permission"))
        }),
        "no wait notice: {notices:?}\n{}",
        machines.a.daemon_log()
    );

    wait_for_idle_close(&machines);
    submit_to(&machines.a, &leaver, "/fake exit 0");
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            notices = facade_notices(&mut caller);
            notices.len() == 2
        }),
        "no end notice: {notices:?}\n{}",
        machines.a.daemon_log()
    );
    assert!(
        !machines
            .a
            .daemon_log()
            .contains("could not deliver a notice"),
        "{}",
        machines.a.daemon_log()
    );
}

/// With a connection saved only from laptop, a notice from devbox after the idle close fails once,
/// with laptop's name in the log, and a request to laptop says why and what to run.
#[test]
fn a_one_way_notice_without_a_connection_is_dropped_and_logged_once() {
    let machines = OnDemand::open("notice-drop");
    configure_remote_fake(&machines.a);
    let creator = machines.b.start_fake("creator");
    let mut caller = McpTestClient::open_configured(&machines.b, &creator.id);
    let child = start_remote_child(&mut caller, &machines, "child");
    wait_for_idle_close(&machines);

    block_for_permission(&machines.a, &child);
    let reach = "Could not reach laptop: it is not connected, and this machine has no saved connection to it. The request did not run.";
    let logged = format!("could not deliver a notice: {reach}");
    assert!(
        wait_until(secs(30) + LOADED_TIMEOUT, || machines
            .a
            .daemon_log()
            .contains(&logged)),
        "{}",
        machines.a.daemon_log()
    );
    std::thread::sleep(secs(5));
    assert_eq!(
        machines
            .a
            .daemon_log()
            .matches("could not deliver a notice")
            .count(),
        1,
        "{}",
        machines.a.daemon_log()
    );
    assert!(!serves_a_session(&machines.b));

    let output = machines.a.run_facade(&["list", "--machine", "laptop"]);
    assert!(!output.status.success());
    assert_eq!(
        stderr(&output).trim_end(),
        format!(
            "Error: {reach}\n  Tip: On laptop, run 'facade machine connect' to connect to this machine, or run 'facade machine add' here to save a connection to laptop."
        )
    );
    assert!(facade_notices(&mut caller).is_empty());
}

/// Over a one-way connection, `send -r` keeps the session open while it waits, so a reply after
/// the usual idle delay still arrives. The session then closes after the usual idle delay.
#[test]
fn a_one_way_send_waiting_for_a_late_reply_keeps_its_session() {
    let machines = OnDemand::open("late-reply");
    let worker = machines.a.start_named_fake("worker", &[]);
    let mut receiver = McpTestClient::open_configured(&machines.a, &worker.id);
    let target = format!("{}@devbox", worker.id);
    let mut shell = machines
        .b
        .command(&test_binaries().facade)
        .args([
            "send",
            "-r",
            "-t",
            "120",
            &target,
            "Run the tests and reply",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut inbox = Value::Null;
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            inbox = receiver.call("read_messages", json!({ "last": 1 }));
            inbox["data"]["messages"] != json!([])
        }),
        "the request did not arrive: {inbox}\n{}",
        machines.b.daemon_log()
    );
    let original = inbox["data"]["messages"][0].clone();

    std::thread::sleep(secs(40));
    assert!(serves_a_session(&machines.a), "{}", machines.b.daemon_log());
    let sent = receiver.call(
        "send_message",
        json!({ "to": original["from"], "reply_to": original["id"], "text": "Tests passed" }),
    );
    assert_eq!(sent["status"], "success", "{sent}");
    assert_eq!(sent["data"]["delivery"], "returned_to_request", "{sent}");
    let replied = Instant::now();
    if !wait_until(secs(10), || shell.try_wait().unwrap().is_some()) {
        let _ = shell.kill();
    }
    let output = shell.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, b"Tests passed\n");

    let [ended] = ended_after(replied, secs(60), &[&|| serves_a_session(&machines.a)])[..] else {
        unreachable!()
    };
    assert!(
        ended.is_some_and(|end| end >= Duration::from_millis(29_000) && end <= secs(45)),
        "the session ended {ended:?} after the reply: {}",
        machines.b.daemon_log()
    );
}

/// Origin saved middle and middle saved provider; origin has used provider through middle once,
/// and both sessions have since closed with `failure` (an SSH fixture file) now on middle.
struct RelayedHop {
    origin: TestHome,
    provider_id: String,
    _middle: TestHome,
    _provider: TestHome,
}

fn relayed_hop_failing(name: &str, failure: &str) -> RelayedHop {
    let origin = TestHome::new(&format!("{name}-origin"));
    let middle = TestHome::new(&format!("{name}-middle"));
    let provider = TestHome::new(&format!("{name}-provider"));
    install_machine_ssh(
        &[
            ("origin", &origin),
            ("middle", &middle),
            ("provider", &provider),
        ],
        &test_binaries().facade,
    );
    name_machine(&origin, "origin");
    let middle_id = name_machine(&middle, "middle");
    let provider_id = name_machine(&provider, "provider");
    add_saved(&middle, "provider", &provider);
    wait_for_route(&middle, &provider_id, &[&provider_id]);
    add_saved(&origin, "middle", &middle);
    wait_for_route(&origin, &provider_id, &[&middle_id, &provider_id]);
    origin.run_facade_ok(&["list", "--machine", "provider"]);

    std::fs::write(middle.folder().join(failure), []).unwrap();
    // NET-16: The provider's route withdrawal starts another 30-second idle period on the first hop.
    assert!(
        wait_until(secs(90), || {
            machine_json(&origin, &provider_id).is_none_or(|row| row.get("route").is_none())
                && machine_json(&origin, &middle_id).is_some_and(|row| row.get("route").is_none())
        }),
        "the idle sessions stayed open: {}",
        origin.daemon_log()
    );
    RelayedHop {
        origin,
        provider_id,
        _middle: middle,
        _provider: provider,
    }
}

/// Where the saved connection to the machine in between fails, a request to the machine behind it
/// names both machines and gives the first hop's reason.
#[test]
fn a_failed_first_hop_names_the_machine_and_the_machine_in_between() {
    // SEC-13. The native SSH client can include both the -i and -F values in its stderr.
    let identity = "/test/private-ssh-identity";
    let config = "/test/private-ssh-config";
    // The other machines stay up until the test ends.
    let RelayedHop {
        origin,
        provider_id,
        _middle: middle,
        _provider,
    } = relayed_hop_failing("hop", "ssh-offline");
    std::fs::write(
        middle.folder().join("ssh-offline-stderr"),
        format!("Warning: Identity file {identity} is not accessible.\n{config}: line 1: diagnostic text\n"),
    )
    .unwrap();
    let output = origin.run_facade(&["list", "--machine", "provider"]);
    assert!(!output.status.success());
    // NET-15. The saved hop's diagnostic preserves the category of the OpenSSH failure.
    let diagnostic = "Could not connect to middle at middle: the connection was refused. \
                      If its address changed, run 'facade machine add' again with the new address.";
    let expected = format!("Could not reach provider through middle: {diagnostic}");
    assert_eq!(
        stderr(&output).trim_end(),
        format!(
            "Error: {expected}\n  Tip: Run 'facade machine list' to check the connection status."
        ),
        "{}",
        origin.daemon_log()
    );
    // A query of every machine says the same, by name.
    let listed = origin.run_facade(&["list"]);
    let said = format!("{}{}", stdout(&listed), stderr(&listed));
    assert!(
        said.contains(&expected) && !said.contains(&provider_id),
        "{said}"
    );
    let direct = origin.run_facade(&["list", "--machine", "middle"]);
    let roster = origin.run_facade(&["machine", "list"]);
    assert!(stderr(&direct).contains(diagnostic), "{}", stderr(&direct));
    assert!(stderr(&roster).contains(diagnostic), "{}", stderr(&roster));
    assert!(wait_until(secs(10), || origin
        .daemon_log()
        .contains("The SSH connection was refused.")));
    for text in [
        stdout(&output),
        stderr(&output),
        said,
        stdout(&direct),
        stderr(&direct),
        stdout(&roster),
        stderr(&roster),
        origin.daemon_log(),
    ] {
        assert!(!text.contains(identity) && !text.contains(config), "{text}");
    }
}

/// SEC-13. A named SSH destination can differ from the public machine name.
#[test]
fn a_saved_ssh_failure_hides_the_destination_and_repair_from_agent_lists() {
    let origin = TestHome::new("private-route-origin");
    let peer = TestHome::new("private-route-peer");
    let destination = "private-route.example";
    install_machine_ssh(
        &[("origin", &origin), (destination, &peer)],
        &test_binaries().facade,
    );
    name_machine(&origin, "origin");
    let peer_id = name_machine(&peer, "lab-peer");
    let observer = origin.start_named_fake("observer", &[]);
    add_saved(&origin, destination, &peer);
    wait_for_route(&origin, &peer_id, &[&peer_id]);
    std::fs::write(peer.folder().join("ssh-offline"), []).unwrap();
    peer.kill_home_processes();
    assert!(wait_until(LOADED_TIMEOUT, || machine_json(
        &origin, &peer_id
    )
    .is_some_and(|row| row.get("route").is_none())));

    let person = origin.run_facade(&["list", "--machine", "lab-peer"]);
    let detail = stderr(&person);
    assert!(
        detail.contains(destination) && detail.contains("facade machine add"),
        "{detail}"
    );

    let mut agent = McpTestClient::open(&origin, &observer.id);
    let listed = agent.call("list_agents", json!({}));
    let row = machine_in(&listed["data"], &peer_id).unwrap_or_else(|| panic!("{listed}"));
    assert_eq!(row["name"], "lab-peer", "{row}");
    assert_eq!(row["state"], "unreachable", "{row}");
    assert_eq!(row["error"], "The SSH connection was refused.", "{row}");
    assert_eq!(row["ssh_error"], "The SSH connection was refused.", "{row}");
    let reply = listed.to_string();
    assert!(
        !reply.contains(destination) && !reply.contains("facade machine add"),
        "{reply}"
    );
}

/// SEC-13. An older hop's response is filtered before it becomes a machine query error.
#[test]
fn a_legacy_hop_cannot_publish_raw_ssh_details() {
    let origin = TestHome::new("legacy-hop-origin");
    let middle = TestHome::new("legacy-hop-middle");
    let leaf = TestHome::new("legacy-hop-leaf");
    install_machine_ssh(
        &[("origin", &origin), ("middle", &middle), ("leaf", &leaf)],
        &test_binaries().facade,
    );
    name_machine(&origin, "origin");
    let middle_id = name_machine(&middle, "middle");
    let leaf_id = name_machine(&leaf, "leaf");
    add_saved(&middle, "leaf", &leaf);
    wait_for_route(&middle, &leaf_id, &[&leaf_id]);

    let key = "/test/legacy-private-identity";
    let config = "/test/legacy-private-config";
    let raw = format!(
        "ssh: connect to host leaf port 22: Connection refused\nPrivate options -i {key} -F {config}"
    );
    let bridge = ObservedMachineLink::handoff(
        &origin,
        &middle,
        json!({
            "kind": "saved",
            "transport": { "kind": "ssh", "ssh_destination": "middle", "remote_home": middle.path },
            "expected_machine_id": middle_id,
        }),
        None,
        Some(json!({
            "code": -32000, "message": raw,
            "data": { "reason": "unavailable", "details": { "message": raw } },
        })),
        None,
    );
    wait_for_route(&origin, &leaf_id, &[&middle_id, &leaf_id]);
    let observer = origin.start_named_fake("observer", &[]);
    std::fs::write(leaf.folder().join("ssh-offline"), []).unwrap();
    leaf.kill_home_processes();
    assert!(wait_until(LOADED_TIMEOUT, || machine_json(
        &origin, &leaf_id
    )
    .is_none_or(|row| row.get("route").is_none())));

    let mut mcp = McpTestClient::open(&origin, &observer.id);
    let listed = mcp.call("list_agents", json!({}));
    let leaf = machine_in(&listed["data"], &leaf_id).unwrap_or_else(|| panic!("{listed}"));
    assert_eq!(leaf["state"], "unreachable", "{leaf}");
    let cause = "The SSH connection was refused.";
    assert_eq!(leaf["error"], cause, "{leaf}");
    observed_frame(&bridge.from_peer, "the legacy route reply", |frame| {
        frame["error"]["message"] == raw
    });

    let person = origin.run_facade(&["list", "--machine", "leaf"]);
    assert_eq!(person.status.code(), Some(1), "{}", stderr(&person));
    assert!(stderr(&person).contains(cause), "{}", stderr(&person));
    let roster = origin.run_facade(&["machine", "list"]);
    let roster_wire = machines_json(&origin).to_string();
    for output in [
        listed.to_string(),
        stdout(&person),
        stderr(&person),
        stdout(&roster),
        stderr(&roster),
        roster_wire,
        origin.daemon_log(),
    ] {
        assert!(
            !output.contains(key) && !output.contains(config),
            "{output}"
        );
    }
}

/// A first hop that needs an SSH login names the machine behind it, not its ID.
#[test]
fn a_first_hop_that_needs_a_login_names_the_machine_behind_it() {
    // The other machines stay up until the test ends.
    let RelayedHop {
        origin,
        provider_id,
        _middle,
        _provider,
    } = relayed_hop_failing("hop-login", "ssh-needs-login");
    let output = origin.run_facade(&["list", "--machine", "provider"]);
    assert!(!output.status.success());
    let said = stderr(&output);
    assert!(
        said.starts_with("Error: Could not connect to machine \"provider\": ")
            && !said.contains(&provider_id),
        "{said}\n{}",
        origin.daemon_log()
    );
}

fn query_with_one_silent_machine(command: &str, operation: &'static str) -> Output {
    let origin = TestHome::new("silent-origin");
    let good = TestHome::new("silent-good");
    let silent = TestHome::new("silent-peer");
    name_machine(&origin, "origin");
    let good_id = name_machine(&good, "good");
    let silent_id = name_machine(&silent, "silent");
    let answering = ObservedMachineLink::open(&origin, &good);
    // The query goes unanswered on an open link while the peer keeps pinging its keeper (KAPI-11).
    let unanswered = ObservedMachineLink::bridge(&origin, &silent, None, Some(operation));
    wait_for_route(&origin, &good_id, &[&good_id]);
    wait_for_route(&origin, &silent_id, &[&silent_id]);

    let pid = silent.daemon_pid().expect("the silent peer's daemon");
    let output = origin.run_facade(&[command]);
    assert!(
        output.status.success(),
        "{}{}",
        stdout(&output),
        stderr(&output)
    );
    let query = |frame: &Value| forwards_call(frame, operation);
    let sent = timed_observed_frame(
        &unanswered.from_front,
        "a query to the silent machine",
        query,
    );
    let budget = &sent.body["params"]["time_left_ms"];
    assert!(
        budget.as_u64().is_some_and(|ms| (1..=10_000).contains(&ms)),
        "{command} sent a query with budget {budget} ms"
    );
    let cancelled = timed_observed_frame(
        &unanswered.from_front,
        "cancellation of the timed-out query",
        |frame| frame["method"] == "cancel" && frame["params"]["id"] == sent.body["id"],
    );
    // Allow the bridge to be scheduled after the daemon's 10-second deadline.
    let waited = cancelled.at.duration_since(sent.at);
    assert!(
        waited < secs(25),
        "{command} query took {waited:?} to cancel"
    );
    let request = observed_frame(&answering.from_front, "a query to the other machine", query);
    observed_frame(&answering.from_peer, "the other machine's reply", |frame| {
        frame["id"] == request["id"] && frame.get("result").is_some()
    });
    wait_for_route(&origin, &silent_id, &[&silent_id]);
    assert_eq!(silent.daemon_pid(), Some(pid));
    output
}

/// NET-26. `facade status` names an awake machine whose query timed out and lists the others.
#[test]
fn status_lists_other_machines_when_one_session_stops_answering() {
    let output = query_with_one_silent_machine("status", "cli.list");
    let said = stdout(&output);
    let row = |name: &str| {
        said.lines()
            .find(|line| line.starts_with(&format!("{name} ")))
            .unwrap_or_else(|| panic!("no {name} row: {said}"))
            .to_owned()
    };
    assert!(
        row("silent").contains("Could not list CLIs: silent: The request timed out."),
        "{said}"
    );
    assert!(!row("good").contains("Could not list CLIs"), "{said}");
}

/// NET-26. `facade resume` warns when an awake machine times out and receives the other machine's reply.
#[test]
fn resume_lists_other_machines_when_one_session_stops_answering() {
    let output = query_with_one_silent_machine("resume", "internal.resume_records");
    let said = stderr(&output);
    let warning = |name: &str| {
        said.lines()
            .find(|line| {
                line.starts_with(&format!(
                    "Warning: Could not get results from machine \"{name}\""
                ))
            })
            .map(str::to_owned)
    };
    let silent_warning = warning("silent").unwrap_or_else(|| panic!("no silent warning: {said}"));
    assert!(silent_warning.contains("The request timed out."), "{said}");
    assert_eq!(warning("good"), None, "{said}");
}
