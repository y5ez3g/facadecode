//! Public Shell grammar, output streams and the records behind the output.

use std::path::Path;
use std::process::{Output, Stdio};

use facade_base::files::real_path;
use facade_scenarios::serde_json::json;
use facade_scenarios::*;

/// `facade <args>` with the test programs on `PATH`, so that `fake` names the test CLI.
fn facade(home: &TestHome, args: &[&str]) -> Output {
    home.command(&test_binaries().facade)
        .env("PATH", home.path_with_test_programs())
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("could not run facade")
}

/// What a command printed and how it exited: stdout, stderr, the exit code.
fn said(output: &Output) -> (String, String, Option<i32>) {
    (stdout(output), stderr(output), output.status.code())
}

/// Whether anything of Facade Framework runs or ran for this home: a socket, or its framework folder.
fn reached(home: &TestHome) -> bool {
    socket_exists(&home.daemon_socket()) || home.path.join("framework").exists()
}

/// The copyable address Facade Framework gives the agent with this ID, such as `a1@host`.
fn address(home: &TestHome, id: &str) -> String {
    home.agent_record(id).expect("the agent is recorded")["address"]
        .as_str()
        .expect("an address")
        .to_string()
}

/// LIFE-10, DAPI-13, SHELL-13: Stop accepts and hides each resolved run before its exit.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the debug keeper gate")]
fn stop_confirms_each_explicit_target_once() {
    let home = TestHome::new("stopmany");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-keeper-stop")]);
    let first = home.start_fake("w1");
    let second = home.start_fake("w2");
    assert!(alive(&first.process) && alive(&second.process));
    assert_eq!(
        said(&home.run_facade(&["stop", "nobody"])),
        (
            String::new(),
            "Error: No active agent or guest matches \"nobody\".\n  Tip: Run 'facade list' to find an agent.\n".into(),
            Some(1)
        )
    );
    assert_eq!(
        said(&home.run_facade(&["stop", &first.address])),
        (
            format!("Stopping w1 ({}).\n", first.address),
            String::new(),
            Some(0)
        )
    );
    home.wait_for_gate("before-keeper-stop");
    assert!(alive(&first.process), "the holder has not signalled w1");
    assert!(alive(&second.process), "w2 stopped too");
    assert_eq!(home.list_state("w1"), None);
    // DAPI-13: the Shell sees an accepted stop as ended; the editor's list and inspection see the
    // run as it is, and the agents watch shows it ended by the stop.
    assert_eq!(
        home.inspect_agent(&first.address)["agent"]["process"],
        "ended"
    );
    // LIFE-4: a name finds the stopping run as its number does, and its stop is accepted once.
    assert_eq!(
        said(&home.run_facade(&["stop", "w1"])),
        (
            format!("Stopping w1 ({}).\n", first.address),
            String::new(),
            Some(0)
        )
    );
    let send = home.run_facade(&["send", &first.address, "blocked"]);
    assert_eq!(send.status.code(), Some(1));
    assert!(stderr(&send).contains("has stopped and cannot receive messages"));
    let attach = json!({"topic": "attach", "args": {"target": &first.address}});
    let mut terminal = connect(&home);
    let refused = terminal.request("watch", attach.clone());
    assert_eq!(refused["error"]["data"]["reason"], "ended", "{refused}");
    let mut editor = DaemonTestClient::open(&home);
    assert_eq!(
        editor.hello("ide", &[1], json!({}))["result"]["api_version"],
        1
    );
    let roster = editor.request("watch", json!({"topic": "agents", "args": {}}));
    let watched = roster["result"]["snapshot"]["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["reference"]["agent_id"] == first.id)
        .expect("the agents watch lists w1")
        .clone();
    assert_eq!(
        (
            &watched["process"],
            &watched["state"],
            &watched["state_detail"]["how"]
        ),
        (&json!("ended"), &json!("ended"), &json!("stopped")),
        "{watched}"
    );
    assert!(watched.get("exit").is_none(), "{watched}");
    assert!(
        editor.call_ok("agent.list", json!({}))["agents"]
            .as_array()
            .unwrap()
            .iter()
            .any(|agent| agent["reference"]["agent_id"] == first.id && agent["state"] != "ended")
    );
    assert_eq!(
        editor.call_ok("agent.inspect", json!({"target": &first.address}))["agent"]["process"],
        "running"
    );
    let attached = editor.request("watch", attach);
    let watch = attached["result"]["watch"]
        .as_u64()
        .expect("the IDE can still attach");
    assert_eq!(
        editor.call_ok(
            "attach.resize",
            json!({"watch": watch, "size": {"cols": 97, "rows": 29}})
        ),
        json!({})
    );
    let refused = editor.request(
        "call",
        json!({"op": "agent.type", "args": {
            "target": &first.address, "input": {"kind": "text", "text": "blocked"}
        }}),
    );
    assert_eq!(refused["error"]["data"]["reason"], "ended", "{refused}");

    let third = home.start_fake("w3");
    assert_eq!(
        said(&home.run_facade(&["stop", "w2", &second.id, &third.address])),
        (
            format!(
                "Stopping w2 ({}).\nStopping w3 ({}).\n",
                second.address, third.address
            ),
            String::new(),
            Some(0)
        )
    );
    assert_eq!(home.list_state("w2"), None);
    assert_eq!(home.list_state("w3"), None);
    home.release_gate("before-keeper-stop");
    assert!(wait_until(LOADED_TIMEOUT, || {
        !alive(&first.process) && !alive(&second.process) && !alive(&third.process)
    }));
}

#[test]
fn stop_keeps_successful_receipts_when_other_targets_fail_and_scopes_skip_guests() {
    let home = TestHome::new("stopscope");
    let first = home.start_fake("Pixel");
    let mut guest = McpTestClient::spawn(&home, home.command(&test_binaries().mcp));
    assert_eq!(guest.call("list_agents", json!({}))["status"], "success");
    let listed = home.list_table();
    let guest_ref = listed.cell(listed.row("Type", "Guest").unwrap(), "Reference");
    home.run_facade_ok(&["rename", guest_ref, "Cursor"]);

    assert_eq!(
        said(&home.run_facade(&["stop", &first.id, "nobody", guest_ref])),
        (
            format!("Stopping Pixel ({}).\n", first.address),
            format!(
                "Error: No active agent or guest matches \"nobody\".\n\
                 Error: Cursor ({guest_ref}) is a guest and cannot be stopped by Facade Framework.\n  \
                 Tip: Run 'facade list' to check running agents and connected guests.\n"
            ),
            Some(1)
        )
    );
    assert!(wait_until(LOADED_TIMEOUT, || !alive(&first.process)));

    let second = home.start_fake("Nova");
    assert_eq!(
        said(&home.run_facade(&["stop", "--local"])),
        (
            format!("Stopping Nova ({}).\n", second.address),
            format!(
                "Note: Skipped 1 connected guest (Cursor {guest_ref}).\n  \
                 Tip: Stop guests from the applications running them.\n"
            ),
            Some(0)
        )
    );
    assert!(wait_until(LOADED_TIMEOUT, || !alive(&second.process)));
    assert_eq!(home.list_table().column("Reference"), [guest_ref]);
}

/// DAPI-6, DAPI-21: Exiting a wait through either cancellation or EOF leaves the run with its holder.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the debug keeper gate")]
fn dapi_21_accepted_stops_survive_cancel_and_eof() {
    for (label, cancel) in [("stop-cancel", true), ("stop-eof", false)] {
        let home = TestHome::new(label);
        home.start_facade_with(&[("FACADE_TEST_GATES", "before-keeper-stop")]);
        let agent = home.start_fake("worker");
        let mut terminal = DaemonTestClient::open(&home);
        terminal.hello("terminal", &[1], json!({}));
        let id = terminal.send(
            "call",
            json!({"op":"agent.stop", "args": {
                "selection": { "kind":"targets", "targets": [&agent.address] }
            }}),
        );
        assert!(wait_until(LOADED_TIMEOUT, || terminal.stop_notices().len() == 1));
        let notice = &terminal.stop_notices()[0];
        assert_eq!(notice["id"], id);
        assert_eq!(notice["result"]["items"][0]["status"], "accepted");
        assert!(alive(&agent.process));
        if cancel {
            assert_eq!(
                terminal.request("cancel", json!({"id": id}))["result"],
                json!({})
            );
            let reply = terminal
                .wait_for_response(id, LOADED_TIMEOUT)
                .expect("cancel ends the wait");
            assert_eq!(reply["error"]["data"]["reason"], "cancelled", "{reply}");
        }
        drop(terminal);
        home.release_gate("before-keeper-stop");
        assert!(wait_until(LOADED_TIMEOUT, || !alive(&agent.process)));
    }
}

#[test]
fn conflicting_list_resume_and_stop_scopes_are_usage_errors_without_starting_facade() {
    let home = TestHome::new("scopeusage");
    let conflict = "Error: Cannot combine '--local' with '--machine'.\n";
    let resume_usage = "Usage:\n  facade resume [--local | --machine <MACHINE>]\n  facade resume [-d|--detach] <REFERENCE>\nRun 'facade resume --help' for examples and options.\n";
    for (args, expected) in [
        (
            &["list", "--local", "--machine", "devbox"][..],
            format!(
                "{conflict}Usage: facade list [--local | --machine <MACHINE>]\n  Tip: Run 'facade list --help' for examples and options.\n"
            ),
        ),
        (
            &["resume", "--local", "--machine", "devbox"],
            format!(
                "{conflict}Usage: facade resume [--local | --machine <MACHINE>]\n  Tip: Run 'facade resume --help' for examples and options.\n"
            ),
        ),
        (
            &["resume", "--local", "a5@laptop"],
            format!(
                "Error: '--local' is only available when listing resumable agents and saved sessions.\n  Tip: Use it without '-d' or <REFERENCE>.\n{resume_usage}"
            ),
        ),
        (
            &["resume", "--machine", "devbox", "a5@devbox"],
            format!(
                "Error: '--machine' is only available when listing resumable agents and saved sessions.\n  Tip: Use it without '-d' or <REFERENCE>.\n{resume_usage}"
            ),
        ),
        (
            &["resume", "-d"],
            "Error: '-d' requires an agent or saved session to resume.\n\
             Usage: facade resume [-d|--detach] <REFERENCE>\n\
             Example: facade resume -d a5@laptop\n  \
             Tip: Run 'facade resume' to find resumable agents and saved sessions.\n"
                .into(),
        ),
        (
            &["stop", "--all", "Nova"],
            "Error: Cannot combine '--all' with <AGENT> targets.\n".into(),
        ),
        (
            &["stop", "--all", "--local"],
            "Error: Cannot combine '--all' with '--local'.\n".into(),
        ),
        (&["stop", "--local", "--machine", "devbox"], conflict.into()),
    ] {
        assert_eq!(
            said(&home.run_facade(args)),
            (String::new(), expected, Some(2)),
            "facade {args:?}"
        );
        assert!(!reached(&home), "facade {args:?} started services");
    }
}

#[test]
fn misplaced_machine_add_options_never_reach_ssh() {
    let home = TestHome::new("add-usage");
    install_machine_ssh(&[("devbox", &home)], &test_binaries().facade);
    let framework = home.path.join("framework");
    let bin = framework.join("bin");
    let launcher = bin.join("facade");
    let original = std::fs::read(&launcher).unwrap();
    assert_eq!(
        said(&home.run_facade(&["machine", "add", "devbox", "--bidirectional"])),
        (
            String::new(),
            "Error: '--bidirectional' was placed after the SSH arguments.\n  \
             Tip: Put Facade Framework options before SSH options and the destination.\n\
             Usage: facade machine add [OPTIONS] <SSH_ARGS>...\n\
             Run 'facade machine add --help' for examples and options.\n"
                .into(),
            Some(2)
        )
    );
    for args in [
        ["machine", "add", "-p", "2222", "--bidirectional", "devbox"],
        ["machine", "add", "devbox", "--home", "other-home", "unused"],
        [
            "machine",
            "add",
            "-p",
            "2222",
            "--home=other-home",
            "devbox",
        ],
    ] {
        let (out, error, code) = said(&home.run_facade(&args));
        assert_eq!((out.as_str(), code), ("", Some(2)), "{args:?}: {error}");
        assert!(
            error.starts_with("Error: '--")
                && error.contains("' was placed after the SSH arguments."),
            "{args:?}: {error}"
        );
    }
    assert!(!socket_exists(&home.daemon_socket()));
    assert!(!socket_exists(&home.keeper_socket()));
    for (dir, only_entry) in [(framework, "bin"), (bin, "facade")] {
        let entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, [only_entry]);
    }
    assert_eq!(std::fs::read(launcher).unwrap(), original);
    assert!(!home.folder().join("ssh-attempts").exists());
}

/// The table's references name the records in their roster order and can be copied into operations.
#[test]
fn roster_refs_work_for_operations_and_removal_keeps_the_empty_roster() {
    let home = TestHome::new("rosterrefs");
    let first = home.start_fake("w1");
    let second = home.start_fake("w2");
    let table = home.list_table();
    assert_eq!(table.column("Reference"), [&second.address, &first.address]);
    for reference in table.column("Reference") {
        let removed = connect(&home).call_ok("agent.remove", json!({ "target": reference }));
        assert_eq!(removed["address"], reference);
    }
    assert!(home.agents().is_empty(), "{:?}", home.agents());
    assert!(!alive(&first.process) && !alive(&second.process));

    assert_eq!(
        said(&home.run_facade(&["list"])),
        (
            String::new(),
            "No running agents or connected guests.\n  Tip: Run 'facade start codex' to start an agent, or 'facade resume' to find resumable agents and saved sessions.\n".into(),
            Some(0)
        )
    );
    let listed = home.agent_list();
    assert_eq!(listed["agents"], json!([]), "{listed}");
    assert_eq!(listed["machines"].as_array().map(Vec::len), Some(1));
    assert_eq!(listed["machines"][0]["state"], "online", "{listed}");

    for option in ["-q", "--quiet", "--json"] {
        let (out, err, code) = said(&home.run_facade(&["list", option]));
        assert_eq!((out.as_str(), code), ("", Some(2)), "{err}");
        assert!(err.contains(option), "{err}");
    }
}

#[test]
fn detached_start_names_the_running_agent() {
    let home = TestHome::new("startdetach");
    for (id, options) in [
        ("a1", &["-d", "--name", "w1"][..]),
        ("a2", &["--detach"][..]),
    ] {
        let args = [&["start"][..], options, &["fake"]].concat();
        let launches = home.project.join(format!("launch-{id}"));
        let launcher = home
            .command(&test_binaries().facade)
            .env("PATH", home.path_with_test_programs())
            .env("FAKECLI_STARTS", &launches)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let launcher_pid = launcher.id() as i32;
        let started = launcher.wait_with_output().unwrap();
        assert_eq!(started.status.code(), Some(0), "{}", stderr(&started));
        let record = home.agent_record(id).expect("a started agent");
        let name = record["name"].as_str().expect("the agent's name");
        let reference = record["address"].as_str().unwrap();
        assert_eq!(
            said(&started),
            (
                format!("Started {name} ({reference}) in the background.\n"),
                String::new(),
                Some(0)
            )
        );
        assert_eq!(record["process"], "running");
        let pid = record["pid"].as_i64().expect("the detached CLI PID") as i32;
        assert_ne!(
            pid, launcher_pid,
            "the launcher exited before checking the fake CLI"
        );
        let process = process_identity(pid);
        assert!(wait_until(LOADED_TIMEOUT, || std::fs::read_to_string(
            &launches
        )
        .is_ok_and(|recorded| recorded == format!("{pid}\n"))));
        let inspected = home.inspect_agent(reference);
        assert_eq!(
            inspected["agent"]["reference"], record["reference"],
            "{inspected}"
        );
        assert_eq!(inspected["agent"]["pid"], pid, "{inspected}");
        assert!(
            alive(&process),
            "the exact detached CLI is alive after the launcher exited zero"
        );
        if id == "a1" {
            assert_eq!(name, "w1");
        }
    }
}

/// The roster, inspection and Shell views refer to the same live process.
#[test]
fn agent_list_inspect_and_status_agree_on_the_record() {
    let home = TestHome::new("agentviews");
    assert_status_starts_the_service(&home);
    let worker = home.start_fake_with("worker", &[("FAKECLI_STATUS", "1")]);
    assert!(wait_for_screen_text(&home, &worker.id, "❯"));
    assert_status_shows_running(&home);
    assert!(wait_until(LOADED_TIMEOUT, || home
        .inspect_agent(&worker.address)["agent"]["state"]
        == "idle"));
    let record = home.agent_record(&worker.id).unwrap();
    let listed = home.agent_list();
    let row = &listed["agents"][0];
    for (row_key, record_key) in [
        ("address", "address"),
        ("name", "name"),
        ("type", "type"),
        ("cli", "cli"),
        ("folder", "cwd"),
    ] {
        assert_eq!(row[row_key], record[record_key], "{row}");
    }
    assert_eq!(row["reference"], record["reference"]);

    let inspected = home.inspect_agent(&worker.id);
    let agent = &inspected["agent"];
    for key in [
        "address", "name", "type", "cli", "cwd", "args", "yolo", "pid",
    ] {
        assert_eq!(agent[key], record[key], "{inspected}");
    }
    let selected = home.inspect_agent(&worker.address);
    let reference = &record["reference"];
    assert_eq!(selected["agent"]["reference"], *reference, "{selected}");
    assert_eq!(selected["agent"]["address"], worker.address, "{selected}");
    assert_eq!(selected["agent"]["state"], "idle", "{selected}");
    assert_eq!(selected["agent"]["process"], "running", "{selected}");
    assert_eq!(selected["agent"]["pid"], worker.pid, "{selected}");
    assert!(selected.get("attachments").is_none(), "{selected}");
    let table = home.list_table();
    let row = table.row("Name", "worker").expect("the active worker");
    assert_eq!(table.cell(row, "Reference"), worker.address);
    assert_eq!(table.cell(row, "Working directory"), agent["cwd"]);
    let detail = home.run_facade_ok(&["status", &worker.address]);
    assert_eq!(
        detail.lines().next().unwrap(),
        format!("worker ({})", worker.address)
    );
    assert_eq!(
        status_field(&detail, "Working directory"),
        agent["cwd"].as_str(),
        "{detail}"
    );
    assert_eq!(
        status_field(&detail, "PID"),
        Some(worker.pid.to_string().as_str()),
        "{detail}"
    );
    assert_eq!(status_field(&detail, "State"), Some("Idle"), "{detail}");

    let mut terminal = TestTerminal::spawn(
        home.command(&test_binaries().facade)
            .args(["attach", &worker.address]),
        100,
        30,
    );
    assert!(
        terminal.wait_for(LOADED_TIMEOUT, |screen| screen.contains("❯")),
        "{}",
        terminal.text()
    );
    let expected = json!([{ "kind": "shell", "machine_id": reference["machine_id"] }]);
    let mut wire = connect(&home);
    let viewed = wire.call_ok("agent.inspect", json!({ "target": reference }));
    assert_eq!(viewed["agent"]["reference"], *reference, "{viewed}");
    assert_eq!(viewed["agent"]["address"], worker.address, "{viewed}");
    assert_eq!(viewed["agent"]["pid"], worker.pid, "{viewed}");
    assert_eq!(viewed["agent"]["state"], "idle", "{viewed}");
    assert_eq!(viewed["attachments"], expected, "{viewed}");
    let attached = home.run_facade_ok(&["status", &worker.address]);
    let (_, machine) = worker.address.rsplit_once('@').expect("machine in address");
    let shown = format!("Shell ({machine})");
    assert_eq!(
        status_field(&attached, "Attached in"),
        Some(shown.as_str()),
        "{attached}"
    );
    terminal.send(b"\x1d");
    assert!(
        terminal
            .wait_exit(LOADED_TIMEOUT)
            .is_some_and(|status| status.success())
    );
    assert!(wait_until(LOADED_TIMEOUT, || home
        .inspect_agent(&worker.address)
        .get("attachments")
        .is_none()));
    assert_eq!(process_identity(worker.pid), worker.process);
}

/// CLI arguments and a name can begin with a dash, even when a word spells an option of Facade Framework.
#[test]
fn a_cli_argument_that_starts_with_a_dash_is_one_value() {
    let home = TestHome::new("dashargs");
    for (number, (name, arg)) in [("p1", "-d"), ("-p2", "-x is wrong"), ("p3", "--help")]
        .into_iter()
        .enumerate()
    {
        let args = home.folder().join(format!("argv-{number}.json"));
        let started = home
            .command(&test_binaries().facade)
            .env("FAKECLI_ARGS", &args)
            .args(["start", "-d", "--name", name, "fake", arg])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(started.status.code(), Some(0), "{}", stderr(&started));
        let id = format!("a{}", number + 1);
        assert_eq!(
            stdout(&started),
            format!(
                "Started {name} ({}) in the background.\n",
                address(&home, &id)
            ),
        );
        assert!(
            wait_until(LOADED_TIMEOUT, || std::fs::read_to_string(&args)
                .ok()
                .and_then(
                    |output| facade_scenarios::serde_json::from_str::<Vec<String>>(&output).ok()
                )
                .is_some_and(|argv| argv.iter().any(|word| word == arg))),
            "missing argument {arg:?}"
        );
        assert!(home.agent_from_watch(name).is_some(), "{name}");
    }
}

/// Options after PROGRAM belong to that program, including current and former Facade Framework options.
#[test]
fn every_word_after_the_program_is_the_program_s() {
    let home = TestHome::new("programwords");
    let script = "printf 'given:%s\\n' \"$*\"; sleep 60";
    let started = facade(
        &home,
        &[
            "start",
            "-d",
            "--name",
            "echoer",
            home.shell_cli(),
            "-c",
            script,
            "sh",
            "--help",
            "--name",
            "x",
            "--machine",
            "gpu",
            "--folder",
            "app",
            "--cwd",
            "old",
            "--",
            "-d",
            "y",
        ],
    );
    assert_eq!(
        said(&started),
        (
            format!(
                "Started echoer ({}) in the background.\n",
                address(&home, "a1")
            ),
            String::new(),
            Some(0)
        )
    );
    assert!(
        wait_until(secs(10), || home.screen("echoer").contains(
            "given:--help --name x --machine gpu --folder app --cwd old -- -d y"
        )),
        "{}",
        home.screen("echoer")
    );
}

/// A CLI option before its name is refused before Facade Framework is reached.
#[test]
fn an_unknown_option_before_the_program_exits_2_without_reaching_facade() {
    let home = TestHome::new("startoption");
    assert_eq!(
        said(&facade(&home, &["start", "--model", "codex"])),
        (
            String::new(),
            concat!(
                "Error: Unknown option '--model' before <CLI>.\n",
                "  Tip: Put Facade Framework options before the CLI name and CLI options after it.\n",
                "Example: facade start codex --model ...\n",
                "Run 'facade start --help' for examples and options.\n"
            )
            .into(),
            Some(2)
        )
    );
    assert!(!reached(&home), "the usage error reached Facade Framework");
}

/// Use the invoking shell's directory for default and relative folders, even with a local selector.
#[test]
fn start_workdir_uses_the_invoking_shell_for_local_paths() {
    let home = TestHome::new("startfolder");
    let listed = connect(&home).call_ok("machine.list", json!({}));
    let local = &listed["machines"][0];
    let machine_id = local["machine_id"].as_str().unwrap();
    let name = local["name"].as_str().unwrap();
    // A machine is selected by its name or its ID, the first 8 digits enough.
    let selector = machine_id[..8].to_string();
    let shell_folder = home.project.join("shell");
    let app_folder = shell_folder.join("my app");
    std::fs::create_dir_all(&app_folder).unwrap();
    let cases: &[(&[&str], &Path)] = &[
        (&[], &shell_folder),
        (&["--workdir", "my app"], &app_folder),
        (&["--workdir", app_folder.to_str().unwrap()], &app_folder),
        (&["--machine", name], &shell_folder),
        (
            &["--machine", &selector, "--workdir", "my app"],
            &app_folder,
        ),
    ];
    for (index, (options, folder)) in cases.iter().enumerate() {
        let launch_pid = home.project.join(format!("start-{index}-pid"));
        let launch_args = home.project.join(format!("start-{index}-args.json"));
        let cli_args = ["--test-flag", "an argument with spaces"];
        let started = home
            .command(&test_binaries().facade)
            .env("PATH", home.path_with_test_programs())
            .env("FAKECLI_STARTS", &launch_pid)
            .env("FAKECLI_ARGS", &launch_args)
            .current_dir(&shell_folder)
            .args(["start", "-d"])
            .args(*options)
            .arg("fake")
            .args(cli_args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            started.status.success(),
            "{options:?}: {}",
            stderr(&started)
        );
        let receipt = stdout(&started);
        let id = started_id(&receipt);
        let address = started_ref(&receipt);
        let record = home.agent_record(&id).unwrap();
        assert_eq!(record["reference"]["machine_id"], machine_id, "{record}");
        let inspected = home.inspect_agent(address);
        let agent = &inspected["agent"];
        assert_eq!(agent["reference"], record["reference"], "{inspected}");
        assert_eq!(agent["address"], address, "{inspected}");
        assert_eq!(agent["cli"], "fake", "{inspected}");
        let pid = agent["pid"].as_i64().unwrap() as i32;
        assert_eq!(record["pid"], pid, "{record}");
        let started_folder = Path::new(record["cwd"].as_str().unwrap());
        assert_eq!(
            real_path(started_folder).unwrap(),
            real_path(folder).unwrap(),
            "{record}"
        );
        assert!(
            wait_until(LOADED_TIMEOUT, || std::fs::read_to_string(&launch_pid)
                .is_ok_and(|pids| pids == format!("{pid}\n"))
                && launch_args.is_file()),
            "the fake CLI did not record its launch for {address}"
        );
        assert!(alive(&process_identity(pid)), "{address} must be live");
        let mut argv: Vec<String> =
            facade_scenarios::serde_json::from_slice(&std::fs::read(&launch_args).unwrap())
                .unwrap();
        let mcp = argv.iter().position(|arg| arg == "--mcp-config").unwrap();
        let run =
            facade_kernel::session::run_folder(&home.path.join("framework/runs"), &id).unwrap();
        assert_eq!(
            real_path(Path::new(&argv[mcp + 1])).unwrap(),
            real_path(&run.join("mcp.json")).unwrap()
        );
        argv.drain(mcp..mcp + 2);
        assert_eq!(argv, cli_args);
    }
}

#[test]
fn start_refuses_old_options_and_an_empty_workdir() {
    let home = TestHome::new("startopts");
    for arguments in [
        &["start", "--cwd", "/work", "fake"][..],
        &["start", "--machine", "gpu", "--cwd=/work", "fake"][..],
        &["start", "--folder", "/work", "fake"][..],
        &["start", "--on", "gpu", "fake"][..],
        &["start", "--workdir", "", "fake"][..],
    ] {
        let (out, err, code) = said(&facade(&home, arguments));
        assert_eq!((out.as_str(), code), ("", Some(2)), "{err}");
        assert!(err.starts_with("Error: "), "{err}");
        let option = arguments
            .iter()
            .rev()
            .find(|word| word.starts_with("--"))
            .unwrap();
        assert!(err.contains(option.split('=').next().unwrap()), "{err}");
        assert!(
            !reached(&home),
            "a usage error reached Facade Framework: {arguments:?}"
        );
    }
}

/// The isolated machine still has a table row and a hint on stderr.
#[test]
fn machine_list_and_remove_on_a_lone_machine() {
    let home = TestHome::new("machinelone");
    let (out, err, code) = said(&facade(&home, &["machine", "list"]));
    let table = Table::parse(&out);
    assert_eq!(
        table.header,
        ["Name", "ID", "State", "Version", "Route", "Saved"]
    );
    assert_eq!(table.rows.len(), 1, "{out}");
    let listed = connect(&home).call_ok("machine.list", json!({}));
    let local = &listed["machines"][0];
    let row = &table.rows[0];
    assert_eq!(table.cell(row, "Name"), local["name"]);
    let id = local["machine_id"].as_str().expect("a machine ID");
    assert_eq!(
        table.cell(row, "ID"),
        facade_base::address::short_machine_id(id)
    );
    for (column, expected) in [("State", "Local"), ("Route", "-"), ("Saved", "-")] {
        assert_eq!(table.cell(row, column), expected, "{out}");
    }
    assert_eq!(
        (err.as_str(), code),
        (
            "No other machines are connected.\n  Tip: Run 'facade machine add devbox' to connect a machine.\n",
            Some(0)
        )
    );
    assert_eq!(
        said(&facade(&home, &["machine", "remove", "nowhere"])),
        (
            String::new(),
            "Error: No machine matches \"nowhere\".\n  Tip: Run 'facade machine list' to find a machine.\n".into(),
            Some(1)
        )
    );
}

#[test]
fn status_on_an_empty_home_starts_the_service() {
    let home = TestHome::new("statusempty");
    assert_status_starts_the_service(&home);
}

/// A sleeping home's status starts its services, as any agent command does, to list what they
/// see.
fn assert_status_starts_the_service(home: &TestHome) {
    let version = facade_base::build_id();
    let (out, err, code) = said(&home.run_facade(&["status"]));
    assert_eq!((err.as_str(), code), ("", Some(0)), "{out}");
    assert!(
        out.starts_with(&format!("Facade Framework {version} is running on ")),
        "{out}"
    );
    assert_eq!(status_field(&out, "Active agents"), Some("0"), "{out}");
    assert!(out.contains("\n\nAvailable CLIs\n"), "{out}");
    for (label, path) in [
        ("Home", home.path.clone()),
        ("Settings", home.path.join("facade.json")),
    ] {
        assert_eq!(status_field(&out, label), path.to_str(), "{out}");
    }
    assert!(home.hello_result().is_some(), "status started no daemon");
}

#[test]
fn status_shows_a_running_facade() {
    let home = TestHome::new("statusrunning");
    home.start_fake("w1");
    assert_status_shows_running(&home);
}

fn assert_status_shows_running(home: &TestHome) {
    let hello = home.hello_result().unwrap();
    let daemon = hello["pid"].as_i64().unwrap();
    let keeper = hello["keeper"]["pid"].as_i64().unwrap();
    let local = connect(home).call_ok("machine.list", json!({}))["machines"][0].clone();
    let name = local["name"].as_str().unwrap();
    let version = facade_base::build_id();
    let (out, err, code) = said(&home.run_facade(&["status"]));
    assert_eq!((err.as_str(), code), ("", Some(0)));
    assert_eq!(
        out.lines().next().unwrap(),
        format!("Facade Framework {version} is running on {name}.")
    );
    assert!(
        out.contains(&format!("\n\nAvailable CLIs\n{name}  ")),
        "{out}"
    );
    for (label, value) in [
        ("Active agents", "1".into()),
        ("Home", home.path.display().to_string()),
        (
            "Settings",
            home.path.join("facade.json").display().to_string(),
        ),
        ("Daemon PID", daemon.to_string()),
        ("Keeper PID", keeper.to_string()),
    ] {
        assert_eq!(status_field(&out, label), Some(value.as_str()), "{out}");
    }
    let launcher = home
        .path
        .join("framework")
        .join("bin")
        .join(format!("facade-mcp{}", std::env::consts::EXE_SUFFIX));
    assert!(
        launcher.is_file(),
        "missing launcher {}",
        launcher.display()
    );
    assert_eq!(
        status_field(&out, "Guest MCP"),
        Some(format!("Add \"{}\" as a stdio server.", launcher.display()).as_str()),
        "{out}"
    );
    let result = connect(home).call_ok("daemon.status", json!({}));
    assert_eq!(result["home"], home.path.to_str().unwrap());
    assert_eq!(
        result["settings_file"],
        home.path.join("facade.json").to_str().unwrap()
    );
    assert_eq!(result["daemon_pid"], daemon);
    assert_eq!(result["keeper_pid"], keeper);
    assert_eq!(result["agent_count"], 1);
    assert_eq!(home.daemon_pid(), Some(daemon as i32));
}

#[test]
fn attach_without_a_console_explains_how_to_read_the_screen() {
    let home = TestHome::new("attachwithoutconsole");
    assert_eq!(
        said(&facade(&home, &["attach", "a3"])),
        (
            String::new(),
            "Error: 'facade attach' requires an interactive terminal.\n  \
             Tip: Run 'facade screen a3' to read its recent terminal output.\n"
                .into(),
            Some(1)
        )
    );
    assert!(!reached(&home));
}

/// Version flags and rejected former commands neither start nor contact the daemon.
#[test]
fn version_flags_and_retired_commands_reach_no_facade() {
    let home = TestHome::new("version");
    for flag in ["-V", "--version"] {
        assert_eq!(
            said(&home.run_facade(&[flag])),
            (
                format!("facade {}\n", facade_base::build_id()),
                String::new(),
                Some(0)
            )
        );
    }
    assert_eq!(
        said(&home.run_facade(&["-v"])),
        (
            String::new(),
            "Error: Unknown option '-v'.\n  Tip: Run 'facade --version' to show the CLI version.\n"
                .into(),
            Some(2)
        )
    );
    for name in ["ls", "rm", "remove", "inspect", "version", "completion"] {
        for args in [&[name][..], &[name, "--help"], &["help", name]] {
            assert_eq!(
                said(&home.run_facade(args)),
                (
                    String::new(),
                    format!(
                        "Error: Unknown command {name:?}.\n  Tip: Run 'facade --help' to see available commands.\n"
                    ),
                    Some(2)
                )
            );
        }
    }
    assert!(
        !reached(&home),
        "a command that needs no Facade Framework reached it"
    );
}
