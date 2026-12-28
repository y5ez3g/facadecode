//! How `facade machine add` and saved routes use SSH, what each machine checks before serving
//! requests and which routes and authorizations `facade machine remove` affects.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use facade_base::paths::decode_home_hex;
use facade_base::ssh::{RemoteSystem, SshMode, ssh_login_args};
use facade_scenarios::serde_json::{self, Value, json};
use facade_scenarios::*;

/// Stdio accepts a machine introduction as its first frame before opening the local daemon.
#[test]
fn dapi_37_machine_serve_passes_only_machine_hello_to_the_daemon() {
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
fn net_47_machine_serve_refuses_invalid_v1_offers_before_opening_the_daemon() {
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
fn net_20_ssh_arguments_for_add_connect_and_saved_sessions() {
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
        expected.extend(["-o", "RemoteCommand=none", DESTINATION].map(OsString::from));
        let login = [DESTINATION.to_owned()];
        let words = ssh_login_args(&login, mode, Some(control), RemoteSystem::Windows).unwrap();
        assert_eq!(words, expected, "{mode:?}");
    }
    assert_eq!(decode_home_hex(HOME_HEX).unwrap(), REMOTE_HOME);
}

#[test]
fn net_12_ovr_7_ssh_refuses_a_newer_remote_home_before_serving() {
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
    let stamp = folder.join(format!(
        "facade{}",
        facade_base::test_support::TEST_BUILD_SUFFIX
    ));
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
fn net_53_a_saved_default_home_uses_one_ssh_login_after_daemon_restart() {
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
fn net_53_an_unstamped_build_uses_the_sequential_ssh_bootstrap() {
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
fn net_54_a_saved_reader_is_replaced_after_the_login_shell_changes() {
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
fn net_54_a_first_cold_dial_can_use_the_sequential_login() {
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
fn net_33_an_authenticated_batch_readd_updates_the_same_saved_machine() {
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
        json!({
            "machine": absent_id, "expected_machine_id": absent_id, "keep_authorization": true,
        }),
    );
    assert_eq!(error_reason(&absent), "not_found", "{absent}");
    let saved = machine_json(&local, &local_id).expect("the local roster row");
    assert_eq!(saved_ssh(&saved, &local_id, &remote_id)["kind"], "saved");

    let removed = daemon.call_ok(
        "machine.remove",
        json!({
            "machine": remote_id, "expected_machine_id": remote_id, "keep_authorization": true,
        }),
    );
    assert_eq!(removed["machine_id"], remote_id);
    assert_eq!(ssh_attempts(&remote), attempts);
}

/// Both removal entry points select a saved route by ID while another peer has the same name.
#[test]
fn net_35_daemon_and_shell_remove_only_the_selected_saved_route() {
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
        json!({
            "machine": "devbox", "expected_machine_id": selected_id, "keep_authorization": true,
        }),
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
fn life_7_net_6_a_saved_destination_refuses_a_different_peer_and_keeps_exact_agent_refs() {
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

/// A one-way add warns what the connection allows and how the other machine can reach this one.
/// A relative remote home is refused before SSH runs.
#[test]
fn net_33_sec_31_35_a_one_way_add_says_how_to_keep_a_connection_open() {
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

#[cfg(all(unix, debug_assertions))]
fn ssh_discovery(home: &TestHome) -> String {
    std::fs::read_to_string(home.folder().join("ssh-discovery")).unwrap_or_default()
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
    fn net_33_sec_32_34_37_38_bidirectional_add_proves_each_key_then_removes_only_the_paired_authorizations()
     {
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
    fn sec_34_failed_return_proof_rolls_back_just_the_return_and_leaves_the_forward_saved() {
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

    /// SEC-36. If `machine.remove` omits both `scope` and `keep_authorization`, the daemon refuses
    /// the request and leaves the saved connection and SSH key intact. With `keep_authorization`
    /// set to `true`, the daemon removes only the saved connection. The response to a repeat
    /// request omits `transport`.
    #[test]
    fn sec_36_removal_requires_a_scope_or_keep_authorization() {
        let local = TestHome::new("unsaid-laptop");
        let remote = TestHome::new("unsaid-devbox");
        let (local_id, remote_id, _, remote_keys) = pair(&local, &remote);
        let added = add_pair(&local, &remote);
        assert_eq!(added.status.code(), Some(0), "{}", stderr(&added));

        let reply = connect(&remote).call("machine.remove", json!({ "machine": local_id }));
        assert_eq!(error_reason(&reply), "invalid_argument", "{reply}");
        assert_eq!(
            reply["error"]["message"],
            "machine.remove requires either a scope or keep_authorization set to true. The saved \
             connection was not removed. If you ran 'facade machine remove', update Facade \
             Framework and try again."
        );
        kept_key(&local, &remote_keys, "laptop", &local_id);
        // The connection saved on `laptop` stays in place, so check which machine saved each
        // connection.
        let is_saved = || {
            let machine = machine_json(&remote, &remote_id).unwrap();
            machine["connections"].as_array().is_some_and(|links| {
                links.iter().any(|link| {
                    link["kind"] == "saved" && link["initiator_machine_id"] == remote_id.as_str()
                })
            })
        };
        assert!(is_saved());

        for was_saved in [true, false] {
            let removed = connect(&remote).call_ok(
                "machine.remove",
                json!({ "machine": local_id, "keep_authorization": true }),
            );
            assert_eq!(removed.get("transport").is_some(), was_saved, "{removed}");
            assert!(!is_saved());
            kept_key(&local, &remote_keys, "laptop", &local_id);
        }
    }

    /// SEC-37. If the remote machine rejects the local SSH key, `remove --bidirectional` reports
    /// that it could not check the remote settings. It removes the local connection and
    /// authorization without trying to log in again.
    #[test]
    fn sec_37_bidirectional_removal_cleans_up_locally_when_the_peer_rejects_the_key() {
        let local = TestHome::new("no-return-laptop");
        let remote = TestHome::new("no-return-devbox");
        let (local_id, _, local_keys, remote_keys) = pair(&local, &remote);
        let added = add_pair(&local, &remote);
        assert_eq!(added.status.code(), Some(0), "{}", stderr(&added));
        kept_key(&local, &remote_keys, "laptop", &local_id);
        fs::write(&remote_keys.authorized, &remote_keys.initial).unwrap();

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

    /// SEC-37. A failed revocation leaves the authorization file unchanged. After the lock problem
    /// is fixed, retrying the same command with the machine ID removes the key.
    #[test]
    fn sec_37_a_failed_revocation_can_be_retried_with_the_machine_s_id() {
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

        connect(&remote).call_ok(
            "machine.remove",
            json!({ "machine": local_id, "keep_authorization": true }),
        );

        let failed = remote.run_facade(&["machine", "remove", "--bidirectional", &local_id]);
        assert_eq!(failed.status.code(), Some(1), "{}", stderr(&failed));
        assert!(
            stderr(&failed).starts_with("Error: Could not revoke SSH authorization for laptop on "),
            "{}",
            stderr(&failed)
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
    fn net_35_sec_36_a_plain_remove_takes_this_machine_s_key_back_and_says_what_it_did() {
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
    fn dapi_38_sec_36_37_a_removal_with_a_scope_takes_each_side_and_says_what_became_of_it() {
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
    fn net_35_sec_37_bidirectional_remove_confirms_peer_identity_before_revoking_remote_authorization()
     {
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
