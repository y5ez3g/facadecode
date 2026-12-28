//! Starting, resuming and stopping agents on another machine and attaching to their terminals.

use std::path::Path;
use std::process::Stdio;

use facade_base::files::real_path;
use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

/// A resume from another machine starts with that machine's login environment, as a start there
/// does. Where the CLI is not on that PATH, a saved session and an ended agent both say so, with
/// the file the login shell reads, rather than that no session matches.
#[cfg(unix)]
#[test]
fn dapi_22_life_24_27_28_net_52_start_59_a_resume_from_another_machine_says_its_cli_is_missing_from_the_login_shell_s_path()
 {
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
        message.contains(
            "is set to \"no-such-cli\", which was not found on PATH. Facade Framework reads PATH \
             from ",
        ) && message.contains(" as a login shell without a terminal")
            && message.contains("\n  Tip: If no-such-cli is installed, add its folder to PATH in ")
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
        said.starts_with(&format!("Error: Could not resume Ada ({}). ", ada.address))
            && login_advice(&said),
        "{said}"
    );
}

/// Location and CLI queries use the target machine. The remote start creates the worktree from
/// that repository's current HEAD, and both Attach clients reach the same terminal.
#[test]
fn life_34_a_remote_start_opens_a_worktree_at_the_remote_head() {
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

/// A temporary link is symmetric. The agent stays on its running machine through a disconnected
/// attach, and its terminal can be operated again once the screen is refreshed.
#[test]
fn life_5_msg_44_two_machines_start_message_attach_and_stop_the_same_agent() {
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
fn life_33_start_folder_uses_the_remote_login_folder_and_requires_absolute_paths() {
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
        said.starts_with("Error: Could not start \"gone\" on second. ")
            && said.contains(
                "clis.gone.program is set to \"no-such-cli\", which was not found on PATH. Facade \
                 Framework reads PATH from "
            )
            && said.contains(" as a login shell without a terminal"),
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
        stderr(&ambiguous).starts_with("Error: More than one machine matches \"second\".\n"),
        "{}",
        stderr(&ambiguous)
    );
}

/// Once the peer accepts raw input, a cut link can hide the result while the bytes still arrive.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the test gate of debug builds")]
fn dapi_40_net_21_raw_input_on_a_cut_peer_link_reports_unknown_and_arrives_once() {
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

/// NET-21: a start whose link breaks before the answer may have begun, so the command does not say
/// that it could not start the agent.
#[test]
fn net_21_a_start_over_a_cut_link_is_not_called_failed() {
    let origin = TestHome::new("start-cut-origin");
    let peer = TestHome::new("start-cut-peer");
    name_machine(&origin, "origin");
    let peer_id = name_machine(&peer, "peer");
    let link = ObservedMachineLink::bridge(&origin, &peer, None, Some("agent.start"));
    wait_for_route(&origin, &peer_id, &[&peer_id]);
    let starting = origin
        .command(&test_binaries().facade)
        .args(["start", "-d", "--machine", "peer", "fake"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    observed_frame(&link.from_front, "the forwarded start", |frame| {
        forwards_call(frame, "agent.start")
    });
    drop(link);
    let output = starting.wait_with_output().unwrap();
    assert_eq!(
        (stdout(&output), stderr(&output), output.status.code()),
        (
            String::new(),
            "Error: peer: The machine session closed. The result is unknown.\n  \
             Tip: Run 'facade machine list' to check the connection status.\n"
                .into(),
            Some(1),
        )
    );
}

/// Only a forwarded call may read the holder's internal agent records.
#[test]
fn sec_12_authenticated_peer_lists_exact_holder_records_and_local_access_is_refused() {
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

/// The first hop stays authenticated while a live subscription loses and regains its provider.
#[test]
fn dapi_33_term_25_a_forwarded_attach_maps_live_peer_changes_and_watch_end() {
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
