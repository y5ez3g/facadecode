//! `facade resume` starts a new run for an ended agent. The agent keeps its identity and CLI
//! session. The new run starts with an empty screen.

use std::io::Write;
use std::path::Path;
use std::process::{Child, Output, Stdio};

use facade_base::process::ProcessIdentity;
use facade_scenarios::resume::*;
use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

fn recorded_cli_args(file: &Path) -> Vec<String> {
    let mut argv = None;
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            argv = std::fs::read_to_string(file)
                .ok()
                .and_then(|text| facade_scenarios::serde_json::from_str(&text).ok());
            argv.is_some()
        }),
        "no complete argv at {}",
        file.display()
    );
    argv.unwrap()
}

/// SHELL-14, LIFE-4: while a stop the daemon accepted waits for the CLI to exit, `facade list`
/// omits the agent, `facade status` and the resume list show it as stopped, and a resume by name
/// waits for the stop and then resumes the agent in its session.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses the debug keeper gate")]
fn dapi_13_life_4_23_24_shell_14_a_resume_right_after_a_stop_waits_for_it_and_resumes() {
    let home = TestHome::new("resume-pending-stop");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-keeper-stop")]);
    let worker = home.start_fake_with("painter", &[("FAKECLI_SESSION", FIRST)]);
    assert!(records_session(&home, "painter", Some(FIRST)));
    let running = home.run_facade(&["resume", "-d", &worker.address]);
    assert_eq!(running.status.code(), Some(1));
    assert_eq!(
        stderr(&running),
        format!(
            "Error: painter ({address}) is already running.\n  Tip: Run 'facade attach {address}' to open its terminal.\n",
            address = worker.address
        )
    );

    let accepted = home.run_facade_ok(&["stop", "painter"]);
    assert!(accepted.starts_with("Stopping painter ("), "{accepted}");
    home.wait_for_gate("before-keeper-stop");
    let listed = home.run_facade_ok(&["list", "--local"]);
    let status = home.run_facade_ok(&["status", "painter"]);
    let offered = home.run_facade_ok(&["resume"]);
    let pending = inspected_agent(&home, "painter");
    let mut resuming = home
        .command(&test_binaries().facade)
        .args(["resume", "-d", "painter"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(secs(1));
    let waited = resuming.try_wait().unwrap().is_none();
    home.release_gate("before-keeper-stop");
    let resumed = resuming.wait_with_output().unwrap();

    assert!(!listed.contains("painter"), "{listed}");
    assert_eq!(
        status_field(&status, "State"),
        Some("Ended (stopped by Shell)"),
        "{status}"
    );
    let table = Table::parse(&offered);
    let row = table
        .row("Reference", &worker.address)
        .unwrap_or_else(|| panic!("the stopping agent is offered: {offered}"));
    assert_eq!(table.cell(row, "State"), "Ended", "{offered}");
    assert_eq!(pending["process"], "ended", "{pending}");
    assert!(waited, "the resume did not wait: {}", stderr(&resumed));
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    let next = home.started_agent(&stdout(&resumed));
    assert_eq!(next.id, worker.id, "{}", stdout(&resumed));
    assert_ne!(next.process, worker.process, "{}", stdout(&resumed));
    assert!(records_session(&home, "painter", Some(FIRST)));
}

/// SHELL-14, LIFE-4: a hundred agents stopped at once resume right away by name. Once the stop
/// returns, `facade list` omits them and `facade status` shows them as stopped. Each agent is Idle
/// before the stop and comes back to Idle after its resume.
#[test]
fn life_4_24_a_hundred_agents_stopped_at_once_resume_right_away_by_name() {
    const AGENTS: usize = 100;
    // START-63: a start or a resume keeps its startup slot until its CLI has started, and the
    // test CLI reports that it has only with FAKECLI_STATUS. A resume gives the new CLI the
    // environment of the command that asks for it.
    const READY: (&str, &str) = ("FAKECLI_STATUS", "1");
    let home = TestHome::new("hundred-resume");
    let names: Vec<String> = (0..AGENTS).map(|n| format!("worker{n}")).collect();
    let sessions: Vec<String> = (0..AGENTS)
        .map(|n| format!("86da4482-2bae-4a45-b193-{n:012x}"))
        .collect();
    // Ten starts at a time keep a slow runner's terminals within their start timeouts.
    let mut workers: Vec<TestAgent> = Vec::new();
    for (names, sessions) in names.chunks(10).zip(sessions.chunks(10)) {
        workers.extend(std::thread::scope(|scope| {
            let starts: Vec<_> = names
                .iter()
                .zip(sessions)
                .map(|(name, session)| {
                    let home = &home;
                    scope.spawn(move || {
                        home.start_fake_with(name, &[("FAKECLI_SESSION", session), READY])
                    })
                })
                .collect();
            starts
                .into_iter()
                .map(|start| start.join().unwrap())
                .collect::<Vec<_>>()
        }));
    }
    for (name, session) in names.iter().zip(&sessions) {
        assert!(records_session(&home, name, Some(session)), "{name}");
    }
    let all_idle = || {
        let table = home.list_table();
        names.iter().all(|name| {
            table
                .row("Name", name)
                .is_some_and(|row| table.cell(row, "State") == "Idle")
        })
    };
    assert!(
        wait_until(LOADED_TIMEOUT, &all_idle),
        "{}",
        home.run_facade_ok(&["list"])
    );

    let stopped = home.run_facade_ok(&["stop", "--local"]);
    let receipts = stopped
        .lines()
        .filter(|line| line.starts_with("Stopping ") || line.starts_with("Stopped "));
    assert_eq!(receipts.count(), AGENTS, "{stopped}");
    let listed = home.run_facade_ok(&["list", "--local"]);
    let words: Vec<&str> = listed.split_whitespace().collect();
    assert!(
        !names.iter().any(|name| words.contains(&name.as_str())),
        "{listed}"
    );
    for name in names.iter().step_by(10) {
        let status = home.run_facade_ok(&["status", name]);
        assert_eq!(
            status_field(&status, "State"),
            Some("Ended (stopped by Shell)"),
            "{name}: {status}"
        );
    }
    let resumed: Vec<Output> = std::thread::scope(|scope| {
        let resumes: Vec<_> = names
            .iter()
            .map(|name| {
                let home = &home;
                scope.spawn(move || {
                    home.command(&test_binaries().facade)
                        .env(READY.0, READY.1)
                        .args(["resume", "-d", name.as_str()])
                        .stdin(Stdio::null())
                        .output()
                        .expect("could not run facade")
                })
            })
            .collect();
        resumes
            .into_iter()
            .map(|resume| resume.join().unwrap())
            .collect()
    });
    for ((worker, name), output) in workers.iter().zip(&names).zip(&resumed) {
        assert!(output.status.success(), "{name}: {}", stderr(output));
        let next = home.started_agent(&stdout(output));
        assert_eq!(next.id, worker.id, "{name}: {}", stdout(output));
        // On Windows, a new process can have the same PID as the process it replaced.
        assert_ne!(next.process, worker.process, "{name}: {}", stdout(output));
    }
    assert!(
        wait_until(LOADED_TIMEOUT, &all_idle),
        "{}",
        home.run_facade_ok(&["list"])
    );
}

/// Starts `facade resume <agent>` as `resume` does, without waiting for it.
fn start_resume(home: &TestHome, agent: &str) -> Child {
    let mut command = home.command(&test_binaries().facade);
    command
        .env("PATH", home.path_with_test_programs())
        .args(["resume", "-d", agent])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.spawn().unwrap()
}

#[test]
fn life_25_start_50_a_resumed_agent_keeps_its_id_name_and_session_and_starts_with_an_empty_screen()
{
    let home = TestHome::new("resume");
    let first = home.start_named_fake("worker", &[("FAKECLI_SESSION", FIRST)]);
    assert!(records_session(&home, "worker", Some(FIRST)));
    let mut wire = connect(&home);
    type_raw(&mut wire, &first.id, "before the resume\r");
    assert!(wait_for_screen_text(&home, "worker", "> before the resume"));
    let before = home.agent_record(&first.id).unwrap();
    wire.call(
        "agent.stop",
        json!({ "selection": { "kind": "targets", "targets": [first.id] } }),
    );
    let resumed = resume(&home, "worker");
    assert!(
        resumed.status.success(),
        "{}{}",
        stdout(&resumed),
        stderr(&resumed)
    );
    let second = home.started_agent(&stdout(&resumed));
    assert_eq!(second.id, first.id, "the agent keeps its ID");
    assert_eq!(second.address, first.address);
    assert_ne!(second.process, first.process);
    let after = home.agent_record(&first.id).unwrap();
    for field in ["agent_id", "name", "cli", "cwd", "created_at", "session"] {
        assert_eq!(after[field], before[field], "{field}");
    }
    assert_eq!(
        (
            after["process"].as_str(),
            after.get("exit"),
            after["pid"].as_i64()
        ),
        (Some("running"), None, Some(second.pid as i64))
    );
    assert!(
        wait_for_screen_text(&home, "worker", &format!("session {FIRST}")),
        "the CLI selected the recorded session"
    );
    let screen = home.run_facade_ok(&["screen", "worker", "--lines", "2000"]);
    assert!(
        !screen.contains("> before the resume"),
        "output from the earlier run is absent: {screen}"
    );
    type_raw(&mut wire, &first.id, "after the resume\r");
    assert!(wait_for_screen_text(&home, "worker", "> after the resume"));
    assert_eq!(
        home.submitted_messages(),
        ["before the resume", "after the resume"]
    );
    let next = home.start_fake("next");
    assert_eq!(next.id, "a2", "a resume takes no agent number");
}

/// An ended agent of a CLI rule this build no longer has, as Cursor's `agent`, removed in 0.0.2, is
/// not offered by `facade resume`; resuming it by name still says why it cannot (LIFE-23).
#[test]
fn life_23_resume_does_not_list_an_agent_whose_cli_rule_this_build_lacks() {
    let home = TestHome::new("resume-gone-rule");
    // A running agent keeps the keeper, which starts the next daemon after the crash below.
    home.start_named_fake("worker", &[]);
    let gone = home.start_named_fake("gone", &[("FAKECLI_SESSION", FIRST)]);
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            inspected_agent(&home, &gone.address)["session"] == FIRST
        }),
        "the session was not recorded"
    );
    home.run_facade_ok(&["stop", &gone.address]);
    assert!(wait_until(LOADED_TIMEOUT, || {
        inspected_agent(&home, &gone.address)["process"] == "ended"
    }));
    let listed = home.run_facade_ok(&["resume"]);
    assert!(
        Table::parse(&listed)
            .row("Reference", &gone.address)
            .is_some(),
        "{listed}"
    );

    rusqlite::Connection::open(home.path.join("framework/facade.db"))
        .unwrap()
        .execute(
            "UPDATE agents SET rule = 'agent' WHERE agent_id = ?1",
            [&gone.id],
        )
        .unwrap();
    let old = home.kill_daemon();
    home.wait_for_daemon_after(old, secs(30))
        .expect("the keeper starts the next daemon");

    let listed = home.run_facade_ok(&["resume"]);
    assert!(
        Table::parse(&listed)
            .row("Reference", &gone.address)
            .is_none(),
        "{listed}"
    );
    let refused = home.run_facade(&["resume", "-d", &gone.address]);
    assert!(!refused.status.success());
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(said.contains("is not in this build"), "{said}");
}

/// The Shell lists a stopped Agent and resumes its session and launch settings, attached by
/// default or in the background with `-d`.
#[test]
fn dapi_22_life_23_25_shell_14_start_48_53_resume_lists_a_stopped_agent_and_reuses_its_launch_choices()
 {
    let home = TestHome::new("resume-choices");
    let first_args = home.folder().join("first-argv.json");
    let mut launch = home.command(&test_binaries().facade);
    launch
        .env("FAKECLI_SESSION", FIRST)
        .env("FAKECLI_ARGS", &first_args);
    let env = launch
        .get_envs()
        .filter_map(|(name, value)| Some((name.to_str()?, value?.to_str()?)))
        .collect::<std::collections::BTreeMap<_, _>>();
    let original = connect(&home).call_ok(
        "agent.start",
        json!({
            "name": "ada", "cli": "fake", "folder": home.project,
            "model": "qa-original", "effort": "low",
            "args": ["qa-saved-argument"],
            "size": { "cols": 80, "rows": 24 },
            "env": env,
        }),
    );
    let address = original["agent"]["address"].as_str().unwrap();
    assert!(address.contains('@'), "{original}");
    let inspect = || inspected_agent(&home, address);
    assert!(
        wait_until(LOADED_TIMEOUT, || inspect()["session"] == FIRST),
        "the first session was not recorded: {}",
        inspect()
    );
    let original = inspect();
    let process = process_of(&original);
    assert_eq!(original["address"], address);
    assert_eq!(original["model"], "qa-original");
    assert_eq!(original["effort"], "low");
    let assert_args = |file: &std::path::Path| {
        let words = recorded_cli_args(file);
        assert!(
            words
                .windows(2)
                .any(|pair| pair == ["--model", "qa-original"]),
            "{words:?}"
        );
        assert!(
            words.windows(2).any(|pair| pair == ["--effort", "low"]),
            "{words:?}"
        );
        assert!(
            words.iter().any(|word| word == "qa-saved-argument"),
            "{words:?}"
        );
    };
    assert_args(&first_args);

    home.run_facade_ok(&["stop", address]);
    assert!(wait_until(LOADED_TIMEOUT, || inspect()["process"] == "ended"));
    let choices = home.run_facade_ok(&["resume"]);
    let table = Table::parse(&choices);
    let row = table
        .row("Reference", address)
        .expect("the stopped agent is listed");
    assert_eq!(table.cell(row, "State"), "Ended", "{choices}");
    assert_eq!(table.cell(row, "Session"), "-", "{choices}");
    let status = home.run_facade_ok(&["status", address]);
    assert_eq!(
        ["Session", "Session ID"].map(|label| status_field(&status, label)),
        [Some("-"), Some(FIRST)],
        "{status}"
    );
    std::fs::write(
        home.path.join("facade.json"),
        r#"{"clis":{"fake":{"model":"qa-new-default","effort":"high"}}}"#,
    )
    .unwrap();
    let check_resume = |before: &ProcessIdentity| {
        let resumed = inspect();
        for field in ["address", "cwd", "session", "model", "effort"] {
            assert_eq!(resumed[field], original[field], "the resume keeps {field}");
        }
        assert_eq!(resumed["process"], "running");
        let process = process_of(&resumed);
        assert_ne!(process, *before);
        process
    };

    let attached_args = home.folder().join("attached-resume-argv.json");
    let mut resume_terminal = TestTerminal::spawn(
        home.command(&test_binaries().facade)
            .env("FAKECLI_ARGS", &attached_args)
            .args(["resume", address]),
        90,
        24,
    );
    assert!(
        resume_terminal.wait_for(LOADED_TIMEOUT, |screen| screen
            .contains(&format!("session {FIRST}"))),
        "foreground resume shows the resumed session: {}",
        resume_terminal.text()
    );
    assert_args(&attached_args);
    let attached = check_resume(&process);
    resume_terminal.send(b"\x1d");
    assert_eq!(
        resume_terminal
            .wait_exit(LOADED_TIMEOUT)
            .and_then(|exit| exit.code()),
        Some(0),
        "Ctrl-] detaches the Shell without ending the agent"
    );
    assert_eq!(inspect()["pid"], attached.pid);
    home.run_facade_ok(&["stop", address]);
    home.wait_for_agent_end("ada");

    let resumed_args = home.folder().join("background-resume-argv.json");
    let outcome = home
        .command(&test_binaries().facade)
        .env("FAKECLI_ARGS", &resumed_args)
        .args(["resume", "-d", address])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(outcome.status.success(), "{}", stderr(&outcome));
    assert_eq!(
        stdout(&outcome),
        format!("Resumed ada ({address}) in the background.\n")
    );
    assert_args(&resumed_args);
    assert!(wait_for_screen_text(
        &home,
        address,
        &format!("session {FIRST}")
    ));
    check_resume(&attached);
}

/// The first open of a pre-snapshot store saves its configured choices for later resumes.
#[test]
fn store_4_a_pre_snapshot_store_captures_the_launch_choices_once_and_uses_them_to_resume() {
    const MACHINE: &str = "e88bc340-a0a3-4f5e-bc82-214042240469";
    let home = TestHome::new("pre-snapshot-resume");
    let folder = facade_base::files::real_path(&home.project).unwrap();
    let folder = folder.to_str().unwrap();
    let runtime = home.path.join("framework");
    facade_base::files::create_private_folder_all(&runtime).unwrap();
    let database = runtime.join("facade.db");
    {
        let db = rusqlite::Connection::open(&database).unwrap();
        db.execute_batch(include_str!("fixtures/store-pre-snapshot.sql"))
            .unwrap();
        db.execute_batch("INSERT INTO numbers VALUES (2); INSERT INTO message_numbers VALUES (1);")
            .unwrap();
        db.execute(
            "INSERT INTO machine VALUES (1, ?1, 'snapshot-host')",
            [MACHINE],
        )
        .unwrap();
        db.execute(
            "INSERT INTO agents
             (agent_id, name, cli, cwd, pid, created_at, exit_code, exit_at, rule, session,
              start_machine_id, root, root_machine_id, yolo, location_id)
             VALUES ('a1', 'ada', 'fake', ?1, 999999999, ?2, 0, ?2, 'fake', ?3,
                     ?4, 'a1', ?4, 1, ?5)",
            rusqlite::params![
                folder,
                facade_base::time::iso_now(),
                FIRST,
                MACHINE,
                facade_base::model::machine::location_id(folder),
            ],
        )
        .unwrap();
        assert_eq!(
            db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert!(
            db.prepare("SELECT launch_options FROM agents").is_err(),
            "the fixture predates launch snapshots"
        );
    }
    assert!(home.hello_result().is_none());

    let set_choices = |model: &str, effort: &str| {
        let settings = json!({ "clis": { "fake": {
            "program": test_binaries().fakecli, "model": model, "effort": effort,
            "args": ["--fixture-config-option"],
        } } });
        std::fs::write(home.path.join("facade.json"), settings.to_string()).unwrap();
    };
    let options = |agent: &Value| {
        assert_eq!(agent["model"], "qa-at-open");
        assert_eq!(agent["effort"], "low");
        assert_eq!(agent["args"], json!([]));
    };

    set_choices("qa-at-open", "low");
    let first_daemon = connect(&home);
    let migrated = inspected_agent(&home, "a1");
    let reference = json!({ "agent_id": "a1", "machine_id": MACHINE });
    assert_eq!(migrated["reference"], reference);
    assert_eq!(migrated["cwd"], folder);
    assert_eq!(migrated["session"], FIRST);
    assert_eq!(migrated["process"], "ended");
    options(&migrated);
    let before = home.lock_record("daemon").unwrap();
    drop(first_daemon);

    // Reopen with different settings before the first resume.
    set_choices("qa-after-open", "high");
    home.kill_home_processes();
    let _reopened = connect(&home);
    assert_ne!(home.lock_record("daemon").unwrap(), before);
    let address = migrated["address"].as_str().unwrap();
    options(&inspected_agent(&home, address));

    let captured = home.folder().join("resumed-argv.json");
    let resumed = home
        .command(&test_binaries().facade)
        .env("FAKECLI_ARGS", &captured)
        .args(["resume", "-d", address])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    assert_eq!(
        stdout(&resumed),
        format!("Resumed ada ({address}) in the background.\n")
    );

    let argv = recorded_cli_args(&captured);
    for [flag, expected] in [
        ["--model", "qa-at-open"],
        ["--effort", "low"],
        ["--resume", FIRST],
    ] {
        let values: Vec<_> = argv
            .windows(2)
            .filter(|pair| pair[0] == flag)
            .map(|pair| pair[1].as_str())
            .collect();
        assert_eq!(values, [expected], "{flag} in {argv:?}");
    }
    assert!(
        argv.iter().all(|word| word != "--fixture-config-option"),
        "{argv:?}"
    );
    let public = inspected_agent(&home, address);
    assert_eq!(public["reference"], reference);
    assert_eq!(public["session"], FIRST);
    assert_eq!(public["process"], "running");
    options(&public);
}

#[test]
fn life_24_start_24_50_resume_refuses_a_running_agent_one_without_a_rule_and_one_without_a_session()
{
    let home = TestHome::new("refusals");
    let running = home.start_named_fake("running", &[("FAKECLI_SESSION", FIRST)]);
    assert!(records_session(&home, "running", Some(FIRST)));
    let mut wire = connect(&home);
    let raw = start_script(&mut wire, &home, "raw", "echo READY; sleep 60");
    let silent = home.start_named_fake("silent", &[]);
    let refused = |home: &TestHome, agent: &str| {
        let output = resume(home, agent);
        assert_eq!(output.status.code(), Some(1), "{agent}");
        stderr(&output)
    };
    assert_eq!(
        refused(&home, "running"),
        format!(
            "Error: running ({0}) is already running.\n  Tip: Run 'facade attach {0}' to open its terminal.\n",
            running.address
        )
    );
    let stopped = wire.call(
        "agent.stop",
        json!({ "selection": { "kind": "targets", "targets": [raw] } }),
    );
    assert!(stopped["result"].is_object(), "{stopped}");
    let reply = wire.call(
        "agent.resume",
        json!({ "target": { "kind": "selector", "selector": "raw" }, "size": { "cols": 80, "rows": 24 } }),
    );
    assert!(reply["error"].is_object(), "{reply}");
    let custom = reply["error"]["message"].as_str().unwrap();
    assert!(
        custom.contains("is a custom program and cannot be resumed"),
        "{custom}"
    );
    wire.call(
        "agent.stop",
        json!({ "selection": { "kind": "targets", "targets": [silent.id] } }),
    );
    let said = refused(&home, "silent");
    assert!(
        said.starts_with("Error: ")
            && said.contains("has no saved session to resume.")
            && !said.contains("(unavailable)"),
        "{said}"
    );
    assert_eq!(
        home.agent_record(&silent.id).unwrap()["process"],
        "ended",
        "a refused resume changes nothing"
    );
}

/// LIFE-24. If the working folder is missing, a resume fails with the same message as a start in
/// that folder, before it reads `facade.json`. The agent's record stays unchanged. Once the folder
/// exists again, the agent resumes in its session.
#[test]
fn life_24_a_resume_without_its_folder_says_so_and_changes_nothing() {
    let home = TestHome::new("resume-no-folder");
    let folder = home.folder().join("gone");
    std::fs::create_dir(&folder).unwrap();
    let started = home
        .command(&test_binaries().facade)
        .env("PATH", home.path_with_test_programs())
        .env("FAKECLI_SESSION", FIRST)
        .args(["start", "-d", "--name", "mover", "--workdir"])
        .arg(&folder)
        .arg("fake")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    assert!(records_session(&home, "mover", Some(FIRST)));
    let id = inspected_agent(&home, "mover")["reference"]["agent_id"].clone();
    let stopped = connect(&home).call_ok(
        "agent.stop",
        json!({ "selection": { "kind": "targets", "targets": [id] } }),
    );
    assert_eq!(stopped["items"][0]["status"], "stopped", "{stopped}");
    let ended = inspected_agent(&home, "mover");
    assert!(
        wait_until(secs(10), || std::fs::remove_dir_all(&folder).is_ok()),
        "{} is still in use",
        folder.display()
    );
    let settings = home.path.join("facade.json");
    let template = std::fs::read(&settings).unwrap();
    std::fs::write(&settings, "{").unwrap();
    let refused = resume(&home, "mover");
    std::fs::write(&settings, template).unwrap();
    assert_eq!(
        (refused.status.code(), stderr(&refused)),
        (
            Some(1),
            format!(
                "Error: The folder {} does not exist.\n",
                ended["cwd"].as_str().unwrap()
            )
        )
    );
    assert_eq!(inspected_agent(&home, "mover"), ended);

    // The refused resume must not keep its claim on the session.
    std::fs::create_dir(&folder).unwrap();
    let resumed = resume(&home, "mover");
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    assert!(records_session(&home, "mover", Some(FIRST)));
    assert_eq!(inspected_agent(&home, "mover")["process"], "running");
}

#[test]
fn start_17_a_hook_from_an_earlier_run_cannot_reach_the_resumed_run() {
    let home = TestHome::new("latehook");
    let agent = home.start_named_fake("worker", &[("FAKECLI_SESSION", FIRST)]);
    assert!(records_session(&home, "worker", Some(FIRST)));
    let earlier = session_file(&home, &agent.id);
    let mut wire = connect(&home);
    wire.call(
        "agent.stop",
        json!({ "selection": { "kind": "targets", "targets": [agent.id] } }),
    );
    assert!(resume(&home, "worker").status.success());
    assert_ne!(
        session_file(&home, &agent.id),
        earlier,
        "the resumed run has a folder of its own"
    );
    let late = run_hook(
        &home,
        &earlier,
        format!(r#"{{"hook_event_name":"SessionStart","session_id":"{SECOND}"}}"#).as_bytes(),
        &[],
    );
    assert!(late.status.success());
    assert!(
        !earlier.parent().unwrap().exists(),
        "the hook never recreates an earlier run's folder"
    );
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert_eq!(home.agent_record(&agent.id).unwrap()["session"], FIRST);
}

#[test]
#[cfg_attr(not(debug_assertions), ignore = "uses a test fault")]
fn a_resume_that_cannot_be_saved_keeps_the_ended_screen() {
    let home = TestHome::new("resumerefusedscreen");
    let worker = home.start_named_fake("worker", &[("FAKECLI_SESSION", FIRST)]);
    assert!(records_session(&home, "worker", Some(FIRST)));
    let mut wire = connect(&home);
    type_raw(&mut wire, &worker.id, "before the refused resume\r");
    let marker = "> before the refused resume";
    assert!(wait_for_screen_text(&home, "worker", marker));
    home.run_facade_ok(&["stop", "worker"]);
    home.wait_for_agent_end("worker");
    home.fault("fail-restart-commit", "");
    let denied = resume(&home, "worker");
    assert_eq!(denied.status.code(), Some(1), "{}", stderr(&denied));
    assert!(
        stderr(&denied).contains("the agent store is temporarily unavailable"),
        "{}",
        stderr(&denied)
    );
    assert_eq!(home.agent_record(&worker.id).unwrap()["process"], "ended");

    let screen = || home.run_facade_ok(&["screen", "worker", "--lines", "2000"]);
    let live = screen();
    drop(wire);
    home.kill_home_processes();
    let replayed = screen();
    assert!(
        live.contains(marker) && replayed.contains(marker),
        "the refused resume keeps the ended screen live and after replay. Live: {live}\nReplayed: {replayed}"
    );
}

#[test]
fn recovery_commits_a_resume_the_interrupted_daemon_could_not_save() {
    let home = TestHome::new("resumecrash");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-restart-commit")]);
    let held = home.start_named_fake("held", &[("FAKECLI_SESSION", FIRST)]);
    let other = home.start_named_fake("other", &[("FAKECLI_SESSION", SECOND)]);
    assert!(
        records_session(&home, "held", Some(FIRST))
            && records_session(&home, "other", Some(SECOND))
    );
    let mut wire = connect(&home);
    type_raw(&mut wire, &held.id, "before the interrupted resume\r");
    let marker = "> before the interrupted resume";
    assert!(wait_for_screen_text(&home, "held", marker));
    wire.call(
        "agent.stop",
        json!({ "selection": { "kind": "targets", "targets": [held.id] } }),
    );
    wire.call(
        "agent.stop",
        json!({ "selection": { "kind": "targets", "targets": [other.id] } }),
    );
    let resuming = {
        let mut command = home.command(&test_binaries().facade);
        command
            .env("PATH", home.path_with_test_programs())
            .args(["resume", "-d", "held"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.spawn().unwrap()
    };
    home.wait_for_gate("before-restart-commit");
    let elsewhere = resume(&home, "other");
    assert!(
        elsewhere.status.success(),
        "another agent resumes meanwhile: {}",
        stderr(&elsewhere)
    );
    let daemon = home.kill_daemon();
    let _ = resuming.wait_with_output();
    home.wait_for_daemon_after(daemon, secs(30))
        .expect("a replacement daemon");
    let recovered = home.agent_record(&held.id).unwrap();
    assert_eq!(
        (recovered["process"].as_str(), recovered.get("exit")),
        (Some("running"), None),
        "{recovered}"
    );
    assert_ne!(
        process_of(&recovered),
        held.process,
        "the resumed process is the agent's now"
    );
    assert!(wait_for_screen_text(
        &home,
        "held",
        &format!("session {FIRST}")
    ));
    let screen = home.run_facade_ok(&["screen", "held", "--lines", "2000"]);
    assert!(
        !screen.contains(marker),
        "the adopted run starts clear: {screen}"
    );
    let again = resume(&home, "held");
    assert_eq!(
        (stdout(&again), stderr(&again), again.status.code()),
        (
            String::new(),
            format!(
                "Error: held ({0}) is already running.\n  Tip: Run 'facade attach {0}' to open its terminal.\n",
                held.address
            ),
            Some(1),
        )
    );
}

/// Two editor connections observe the same stop, join one overlapping resume, and receive the
/// same removal.
#[test]
fn life_28_two_editor_connections_resume_one_stopped_process() {
    let home = TestHome::new("resumemembers");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-restart-commit")]);
    let folder = facade_base::files::real_path(&home.project).unwrap();
    let editor = || {
        let mut wire = DaemonTestClient::open(&home);
        let hello = wire.hello("ide", DAEMON_API_VERSIONS, json!({}));
        assert_eq!(hello["result"]["api_version"], 1, "{hello}");
        wire
    };
    let mut first = editor();
    let mut second = editor();
    let env = json!({
        "PATH": home.path_with_test_programs(), "FACADE_HOME": home.path,
        "FAKECLI_LOG": home.fake_log, "FAKECLI_SESSION": FIRST,
    });
    // PowerShell needs SystemRoot to run the session hook on Windows.
    #[cfg(windows)]
    let env = {
        let mut env = env;
        env["SystemRoot"] = json!(std::env::var("SystemRoot").unwrap());
        env
    };
    let started = first.call(
        "agent.start",
        json!({
            "cli": "fake", "name": "worker", "folder": folder,
            "env": env, "size": { "cols": 80, "rows": 24 },
        }),
    );
    let record = &started["result"]["agent"];
    let address = record["address"].as_str().expect("the copyable address");
    let reference = &record["reference"];
    let id = reference["agent_id"]
        .as_str()
        .unwrap_or_else(|| panic!("{started}"));
    let pid = record["pid"].as_i64().expect("the original PID") as i32;
    let original = process_identity(pid);
    assert!(records_session(&home, "worker", Some(FIRST)));

    let watch = |wire: &mut DaemonTestClient| {
        let reply = wire.request("watch", json!({ "topic": "agents", "args": {} }));
        reply["result"]["watch"]
            .as_u64()
            .unwrap_or_else(|| panic!("{reply}"))
    };
    let (a, b) = (watch(&mut first), watch(&mut second));
    let stopped = first.call(
        "agent.stop",
        json!({ "selection": { "kind": "targets", "targets": [address] } }),
    );
    assert!(stopped["result"].is_object(), "{stopped}");
    assert!(
        wait_until(secs(15), || !alive(&original)),
        "the original process has ended"
    );
    for (wire, watch) in [(&first, a), (&second, b)] {
        assert!(
            wait_until(secs(10), || wire.changes(watch).iter().any(|event| {
                let agent = &event["change"]["agent"];
                agent["reference"] == *reference
                    && agent["process"] == "ended"
                    && agent["address"] == address
            })),
            "both editors see the same stopped record: {:?}",
            wire.changes(watch)
        );
    }

    let resume = json!({
        "op": "agent.resume",
        "args": { "target": { "kind": "agent", "reference": reference }, "env": env, "size": { "cols": 80, "rows": 24 } }
    });
    let pending = first.send("call", resume.clone());
    home.wait_for_gate("before-restart-commit");
    let joining = second.send("call", resume);
    let premature = second.wait_for_response(joining, secs(1));
    home.release_gate("before-restart-commit");
    assert!(
        premature.is_none(),
        "the second request waits for the first: {premature:?}"
    );
    let a_result = first
        .wait_for_response(pending, LOADED_TIMEOUT)
        .expect("the first resume answers");
    let b_result = second
        .wait_for_response(joining, LOADED_TIMEOUT)
        .expect("the second resume answers");
    let next_pid = a_result["result"]["agent"]["pid"]
        .as_i64()
        .expect("the first resume starts a process");
    assert_ne!(process_identity(next_pid as i32), original);
    for reply in [a_result, b_result] {
        let resumed = &reply["result"]["agent"];
        assert_eq!(resumed["reference"], *reference, "{reply}");
        assert_eq!(resumed["pid"], next_pid, "{reply}");
        assert_eq!(resumed["address"], address, "{reply}");
        assert_eq!(resumed["session"], FIRST, "{reply}");
    }
    assert_eq!(
        home.agents()
            .into_iter()
            .map(|agent| agent["pid"].clone())
            .collect::<Vec<_>>(),
        [json!(next_pid)]
    );

    let removed = second.call("agent.remove", json!({ "target": reference }));
    assert!(removed["result"].is_object(), "{removed}");
    for (wire, watch) in [(&mut first, a), (&mut second, b)] {
        assert!(
            wait_until(secs(10), || wire.changes(watch).iter().any(
                |event| event["change"]["kind"] == "removed"
                    && event["change"]["agent_id"] == id
                    && event["change"]["cause"] == "removed"
            )),
            "{:?}",
            wire.changes(watch)
        );
        let snapshot = wire.request("watch", json!({ "topic": "agents", "args": {} }));
        assert_eq!(
            snapshot["result"]["snapshot"]["agents"],
            json!([]),
            "{snapshot}"
        );
        let refused = wire.call("agent.inspect", json!({ "target": reference }));
        assert_eq!(error_reason(&refused), "not_found", "{refused}");
    }
}

#[test]
fn an_agent_whose_terminal_closed_resumes_and_keeps_logging_its_screen() {
    let home = TestHome::new("closedresume");
    let agent = home.start_named_fake("worker", &[("FAKECLI_SESSION", FIRST)]);
    assert!(records_session(&home, "worker", Some(FIRST)));
    let mut wire = connect(&home);
    type_raw(&mut wire, &agent.id, "before the end\r");
    assert!(wait_for_screen_text(&home, "worker", "> before the end"));
    drop(wire);
    // Both services and the CLI end together; the next daemon finds the terminal closed.
    home.kill_home_processes();
    let listed = inspected_agent(&home, &agent.address);
    assert_eq!(listed["exit"]["reason"], "terminal_closed", "{listed}");
    let resumed = resume(&home, "worker");
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    let resumed = home.started_agent(&stdout(&resumed));
    assert_eq!(resumed.address, agent.address);
    assert_ne!(resumed.process, agent.process);
    let mut wire = connect(&home);
    type_raw(&mut wire, &agent.id, "after the resume\r");
    assert!(wait_for_screen_text(&home, "worker", "> after the resume"));
    // End the resumed run, so no CLI can draw the screen again: what the next daemon shows comes
    // from the screen log alone.
    wire.call(
        "agent.stop",
        json!({ "selection": { "kind": "targets", "targets": [agent.id] } }),
    );
    drop(wire);
    home.kill_daemon();
    let screen = home.run_facade_ok(&["screen", "worker", "--lines", "2000"]);
    assert!(
        screen.contains("> after the resume"),
        "the resumed run's output is logged: {screen}"
    );
    assert!(
        !screen.contains("> before the end"),
        "replaying the log keeps the earlier run's output cleared: {screen}"
    );
}

#[test]
fn a_screen_viewer_reattaches_to_the_same_agent_after_resume() {
    let home = TestHome::new("watchresume");
    let agent = home.start_named_fake("worker", &[("FAKECLI_SESSION", FIRST)]);
    assert!(records_session(&home, "worker", Some(FIRST)));
    let mut watcher = connect(&home);
    let watch_screen = |wire: &mut DaemonTestClient| {
        let watched = wire.request(
            "watch",
            json!({ "topic": "attach", "args": { "target": agent.address } }),
        );
        assert_eq!(
            watched["result"]["snapshot"]["address"], agent.address,
            "{watched}"
        );
        assert_eq!(
            watched["result"]["snapshot"]["process"], "running",
            "{watched}"
        );
        watched["result"]["watch"]
            .as_u64()
            .expect("the screen watch")
    };
    let first = watch_screen(&mut watcher);
    let mut wire = connect(&home);
    let stopped = wire.call(
        "agent.stop",
        json!({ "selection": { "kind": "targets", "targets": [agent.address] } }),
    );
    assert!(stopped["result"].is_object(), "{stopped}");
    assert!(
        wait_until(secs(10), || watcher
            .changes(first)
            .iter()
            .any(|event| { event["change"]["kind"] == "exit" })),
        "the first viewer receives the run's exit: {:?}",
        watcher.changes(first)
    );
    assert!(resume(&home, "worker").status.success());
    let second = watch_screen(&mut watcher);
    assert_ne!(first, second);
    type_raw(&mut wire, &agent.id, "after the resume\r");
    assert!(wait_for_screen_text(&home, "worker", "> after the resume"));
    assert!(wait_until(secs(10), || {
        let output: Vec<_> = watcher
            .changes(second)
            .iter()
            .filter_map(|event| event["change"]["data"].as_str())
            .flat_map(|data| facade_base::base64::decode(data).unwrap())
            .collect();
        String::from_utf8_lossy(&output).contains("after the resume")
    }));
    let original = watcher.changes(first);
    assert_eq!(
        original.last().expect("a final change")["change"]["kind"],
        "exit",
        "{original:?}"
    );
}

/// Input that waited for room when its run ended, and retries only after the agent resumed, never
/// reaches the new CLI.
// Input waiting for room is Unix's: a pseudo console's host reads all its input.
#[cfg(unix)]
#[test]
fn input_waiting_when_its_run_ends_never_reaches_the_resumed_run() {
    let home = TestHome::new("waitinginput");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-input-retry")]);
    let agent = home.start_named_fake(
        "worker",
        &[("FAKECLI_SESSION", FIRST), ("FAKECLI_IGNORE_INPUT", "1")],
    );
    assert!(records_session(&home, "worker", Some(FIRST)));
    let mut waiting = connect(&home);
    let target = home.inspect_agent(&agent.address)["agent"]["reference"].clone();
    // Fill the agent's waiting input: the CLI reads none of it.
    let filled = waiting.call(
        "agent.type",
        json!({
            "target": target, "input": {
                "kind": "raw", "raw": facade_base::base64::encode(&vec![b'x'; 1024 * 1024]),
            },
        }),
    );
    assert!(filled["result"].is_object(), "{filled}");
    waiting.write(&json!({
        "jsonrpc": "2.0", "method": "call",
        "params": {
            "op": "agent.type",
            "args": {
                "target": target, "input": {
                    "kind": "raw", "raw": facade_base::base64::encode(&vec![b'O'; 512 * 1024]),
                },
            },
        },
    }));
    // The run ends while that input waits for room: input that arrives after the end is refused,
    // and never waits.
    home.wait_for_gate("input-without-room");
    let mut wire = connect(&home);
    wire.call(
        "agent.stop",
        json!({ "selection": { "kind": "targets", "targets": [agent.id] } }),
    );
    home.wait_for_gate("before-input-retry");
    let resumed = resume(&home, "worker");
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    assert!(wait_for_screen_text(
        &home,
        "worker",
        &format!("session {FIRST}")
    ));
    home.release_gate("before-input-retry");
    // Typing sent after the waiting input on its connection runs once that input is done with.
    type_raw(&mut waiting, &agent.id, "fresh\r");
    assert!(wait_for_screen_text(&home, "worker", "> fresh"));
    assert!(
        !home
            .run_facade_ok(&["screen", "worker", "--lines", "2000"])
            .contains("OOO"),
        "no input of the ended run reached the new CLI"
    );
    assert_eq!(home.submitted_messages(), ["fresh"]);
}

/// A resume waits for the ended run's exit to be saved, so the saved record ends with the new
/// process and no exit.
#[test]
fn life_28_a_resume_waits_for_the_ended_run_s_exit_to_be_saved_before_saving_its_own_run() {
    let home = TestHome::new("exitwriter");
    home.start_named_fake("worker", &[("FAKECLI_SESSION", FIRST)]);
    assert!(records_session(&home, "worker", Some(FIRST)));
    // Both services and the CLI end; the next daemon cannot save the closed terminal's exit until
    // the fault goes.
    home.kill_home_processes();
    home.fault("fail-exit-commit", "");
    home.start_facade_with(&[("FACADE_TEST_GATES", "marks")]);
    home.wait_for_gate("failed-exit-commit");
    let resuming = start_resume(&home, "worker");
    home.wait_for_gate("waiting-for-previous-run");
    std::fs::remove_file(home.path.join("framework/fail-exit-commit")).unwrap();
    let resumed = resuming.wait_with_output().unwrap();
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    let new = home.started_agent(&stdout(&resumed));
    let database = rusqlite::Connection::open(home.path.join("framework/facade.db")).unwrap();
    let (pid, exit_at): (i64, Option<String>) = database
        .query_row(
            "SELECT pid, exit_at FROM agents WHERE agent_id = 'a1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (pid, exit_at),
        (new.pid as i64, None),
        "the earlier exit was saved first, then replaced by the resumed run"
    );
}

/// LIFE-25: a resume continues the session that the ended run saved last, also where that run
/// switched to it just before it ended and has yet to save it.
#[test]
fn life_25_a_resume_continues_the_session_that_the_ended_run_saves_last() {
    let home = TestHome::new("lastsession");
    home.start_facade_with(&[("FACADE_TEST_GATES", "before-last-session-commit")]);
    let agent = home.start_named_fake("worker", &[("FAKECLI_SESSION", FIRST)]);
    assert!(records_session(&home, "worker", Some(FIRST)));
    // While the CLI runs, the switch cannot be saved: only the last read, after its end, saves it.
    home.fault("fail-session-commit", "");
    let mut wire = connect(&home);
    type_raw(&mut wire, &agent.id, &format!("/session {SECOND}\r"));
    let switched = format!("session {SECOND}");
    assert!(wait_for_screen_text(&home, "worker", &switched));
    type_raw(&mut wire, &agent.id, "\x04");
    home.wait_for_gate("before-last-session-commit");
    home.wait_for_agent_end("worker");
    std::fs::remove_file(home.path.join("framework/fail-session-commit")).unwrap();
    let resuming = start_resume(&home, "worker");
    home.wait_for_gate("waiting-for-previous-run");
    home.release_gate("before-last-session-commit");
    let resumed = resuming.wait_with_output().unwrap();
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    assert!(
        wait_for_screen_text(&home, "worker", &switched),
        "the CLI got the session of the switch: {}",
        home.run_facade_ok(&["screen", "worker"])
    );
    assert_eq!(home.agent_record(&agent.id).unwrap()["session"], SECOND);
}

/// Resuming a saved session whose agent was removed creates a new agent and passes the original
/// session to the CLI.
#[test]
fn life_27_start_52_resuming_a_saved_session_after_removal_creates_a_new_agent() {
    let home = TestHome::new("continue");
    std::fs::write(
        home.path.join("facade.json"),
        json!({ "clis": { "claude": { "type": "claude", "program": test_binaries().fakecli } } })
            .to_string(),
    )
    .unwrap();
    let path = home.test_path();
    let other = home.folder().join("another-folder");
    std::fs::create_dir(&other).unwrap();
    for (project, session) in [(&home.project, FIRST), (&other, SECOND)] {
        // As Claude Code writes it: under its working folder with links resolved, even when the
        // folder was given through a link.
        let project = facade_base::files::real_path(project).unwrap();
        let project_name: String = project
            .to_string_lossy()
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
            .collect();
        let history = home.user_home().join(".claude/projects").join(project_name);
        std::fs::create_dir_all(&history).unwrap();
        std::fs::write(
            history.join(format!("{session}.jsonl")),
            format!(
                "{}\n",
                json!({
                    "type": "user", "sessionId": session, "cwd": project,
                    "message": { "role": "user", "content": "resume this saved conversation" }
                })
            ),
        )
        .unwrap();
    }
    let file = home.folder().join("after.args");
    home.start_facade_with(&[]);
    let mut wire = DaemonTestClient::open(&home);
    let hello = wire.request(
        "hello",
        json!({ "api_versions": [1], "build": "test", "kind": "terminal" }),
    );
    assert_eq!(hello["result"]["api_version"], 1, "{hello}");
    let local = &hello["result"]["machine_id"];
    let args = json!({
        "target": { "kind": "selector", "selector": format!("claude:{FIRST}"), "folder": home.project },
        "env": { "PATH": path },
        "size": { "cols": 80, "rows": 24 },
    });
    let first = wire.call("agent.resume", args);
    let before = first["result"]["agent"]["address"]
        .as_str()
        .unwrap_or_else(|| panic!("{first}"));
    assert_eq!(first["result"]["agent"]["session"], FIRST);
    assert_eq!(first["result"]["from_saved_session"], true, "{first}");
    home.run_facade_ok(&["stop", before]);
    let removed = wire.call_ok(
        "agent.remove",
        json!({ "target": first["result"]["agent"]["reference"] }),
    );
    assert_eq!(removed["reference"], first["result"]["agent"]["reference"]);
    let mut target = None;
    for (folder, session) in [(&home.project, FIRST), (&other, SECOND)] {
        let candidates = wire.call_ok(
            "agent.resume_list",
            json!({
                "scope": { "kind": "local" }, "folder": folder, "folder_scope": "all",
            }),
        );
        let machines = candidates["machines"].as_array().unwrap();
        assert_eq!(machines.len(), 1, "{candidates}");
        assert_eq!(&machines[0]["machine_id"], local, "{candidates}");
        let items = candidates["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "{candidates}");
        let saved = &items[0]["target"];
        assert_eq!(
            saved,
            &json!({
                "kind": "session", "machine_id": local, "cli": "claude", "session": session, "folder": folder,
            })
        );
        if session == FIRST {
            target = Some(saved.clone());
        }
        let listed = home
            .command(&test_binaries().facade)
            .current_dir(folder)
            .args(["resume", "--local"])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(listed.status.code(), Some(0), "{}", stderr(&listed));
        assert_eq!(
            stderr(&listed),
            "  Tip: Run 'facade resume <REFERENCE>' to resume an agent or saved session.\n"
        );
        let table = Table::parse(&stdout(&listed));
        assert_eq!(table.column("Type"), ["Session"]);
        assert_eq!(table.column("Reference"), [&session[..8]]);
        assert_eq!(table.column("State"), ["Saved"]);
        assert_eq!(table.column("Session"), ["resume this saved conversation"]);
    }
    let started = wire.call(
        "agent.resume",
        json!({
            "target": target.expect("the exact target returned for the first folder"),
            "env": { "PATH": path, "FAKECLI_ARGS": file },
            "size": { "cols": 80, "rows": 24 },
        }),
    );
    let address = started["result"]["agent"]["address"]
        .as_str()
        .unwrap_or_else(|| panic!("{started}"));
    assert_ne!(address, before, "a new agent");
    let words = recorded_cli_args(&file);
    assert_eq!(
        words
            .windows(2)
            .filter(|pair| pair[0] == "--resume")
            .collect::<Vec<_>>(),
        [vec!["--resume", FIRST]],
        "{words:?}"
    );
    assert!(
        wait_for_screen_text(&home, address, &format!("session {FIRST}")),
        "the CLI continued the session"
    );
    let record = &started["result"]["agent"];
    let id = record["reference"]["agent_id"]
        .as_str()
        .unwrap_or_else(|| panic!("the new agent ID: {record}"));
    let name = record["name"].as_str().expect("the new agent's name");
    let event = format!(r#"{{"hook_event_name":"SessionStart","session_id":"{FIRST}"}}"#);
    let reported = run_hook(&home, &session_file(&home, id), event.as_bytes(), &[]);
    assert!(reported.status.success(), "{}", stderr(&reported));
    assert!(
        records_session(&home, name, Some(FIRST)),
        "the new agent records the session its CLI continued: {}",
        inspected_agent(&home, address)
    );
}

/// Facade keeps an agent's native session name in its record. `agent.inspect`, `agent.list`, the agents
/// subscription and `agent.resume_list` give it from the record to an editor as to a Terminal,
/// also after the daemon restarts, and `agent.resume_list` never reads the CLI's files for it.
/// (DAPI-17, DAPI-22, STORE-3)
#[cfg(unix)]
#[test]
fn dapi_17_22_every_caller_reads_the_session_name_kept_in_the_agent_s_record() {
    let home = TestHome::new("recorded-session-name");
    std::fs::write(
        home.path.join("facade.json"),
        json!({ "clis": { "claude": { "type": "claude", "program": test_binaries().fakecli } } })
            .to_string(),
    )
    .unwrap();
    home.save_claude_session(FIRST, "the first conversation");
    let terminal = || connect(&home);
    let editor = || {
        drop(connect(&home));
        let mut wire = DaemonTestClient::open(&home);
        let hello = wire.hello("ide", DAEMON_API_VERSIONS, json!({}));
        assert_eq!(hello["result"]["api_version"], 1, "{hello}");
        wire
    };
    let started = home
        .command(&test_binaries().facade)
        .args(["resume", "-d", &FIRST[..8]])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    let mut ide = editor();
    let listed = ide.call_ok("agent.list", json!({}));
    let reference = listed["agents"][0]["reference"].clone();
    let id = reference["agent_id"].as_str().unwrap().to_string();
    let address = listed["agents"][0]["address"].as_str().unwrap().to_string();
    let inspected = |wire: &mut DaemonTestClient| {
        let result = wire.call_ok("agent.inspect", json!({ "target": reference }));
        assert_eq!(result["agent"]["session_name"], result["session_name"]);
        result["session_name"].clone()
    };
    // Captured with its session.
    assert!(
        wait_until(LOADED_TIMEOUT, || inspected(&mut ide)
            == "the first conversation"),
        "{}",
        inspected(&mut ide)
    );
    assert_eq!(inspected(&mut terminal()), "the first conversation");
    for mut wire in [editor(), terminal()] {
        let listed = wire.call_ok("agent.list", json!({}));
        assert_eq!(
            listed["agents"][0]["session_name"], "the first conversation",
            "{listed}"
        );
    }
    let snapshot = ide.request("watch", json!({ "topic": "agents", "args": {} }));
    let watch = snapshot["result"]["watch"].as_u64().unwrap();
    let agents = &snapshot["result"]["snapshot"]["agents"];
    assert_eq!(
        agents[0]["session_name"], "the first conversation",
        "{snapshot}"
    );

    // A rename in the CLI shows once the agent ends, in a change of the subscription.
    let project = facade_base::files::real_path(&home.project).unwrap();
    let folder: String = project
        .to_string_lossy()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    let transcript = home
        .user_home()
        .join(".claude/projects")
        .join(folder)
        .join(format!("{FIRST}.jsonl"));
    let rename = |name: &str| {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&transcript)
            .unwrap();
        let record = json!({ "type": "custom-title", "sessionId": FIRST, "customTitle": name });
        writeln!(file, "{record}").unwrap();
    };
    rename("Renamed in the CLI");
    assert_eq!(
        inspected(&mut ide),
        "the first conversation",
        "no live lookup"
    );
    home.run_facade_ok(&["stop", &address]);
    assert!(
        wait_until(LOADED_TIMEOUT, || ide.changes(watch).iter().any(|event| {
            let agent = &event["change"]["agent"];
            agent["reference"] == reference && agent["session_name"] == "Renamed in the CLI"
        })),
        "{:?}",
        ide.changes(watch)
    );
    let resume_row = |wire: &mut DaemonTestClient| {
        let started = std::time::Instant::now();
        let listed = wire.call_ok("agent.resume_list", json!({ "folder": project }));
        let took = started.elapsed();
        let row = listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["agent"] == reference)
            .unwrap_or_else(|| panic!("{listed}"))
            .clone();
        (row["session_name"].clone(), took)
    };
    for mut wire in [editor(), terminal()] {
        assert_eq!(resume_row(&mut wire).0, "Renamed in the CLI");
    }

    // A later rename while it is ended shows nowhere: the record is the source.
    rename("Renamed while ended");
    let restarted = home.kill_daemon();
    assert!(wait_until(LOADED_TIMEOUT, || home
        .hello_result()
        .is_none_or(
            |hello| hello["pid"].as_i64() != Some(i64::from(restarted.pid))
        )));
    for mut wire in [editor(), terminal()] {
        assert_eq!(inspected(&mut wire), "Renamed in the CLI");
        assert_eq!(resume_row(&mut wire).0, "Renamed in the CLI");
        let snapshot = wire.request("watch", json!({ "topic": "agents", "args": {} }));
        let agents = snapshot["result"]["snapshot"]["agents"]
            .as_array()
            .unwrap()
            .clone();
        let agent = agents.iter().find(|agent| agent["reference"] == reference);
        assert_eq!(
            agent.unwrap()["session_name"],
            "Renamed in the CLI",
            "{snapshot}"
        );
    }

    // A lookup of the agent's session now blocks: its run's session report is a pipe no one
    // writes. The resume list does not read it.
    let report = session_file(&home, &id);
    std::fs::remove_file(&report).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(&report)
        .status()
        .unwrap();
    assert!(made.success());
    for mut wire in [editor(), terminal()] {
        let (name, took) = resume_row(&mut wire);
        assert_eq!(name, "Renamed in the CLI");
        assert!(
            took < std::time::Duration::from_secs(1),
            "the resume list took {took:?}"
        );
        eprintln!("agent.resume_list answered in {took:?}");
    }
}

fn start_without_a_session_name(home: &TestHome) {
    std::fs::write(
        home.path.join("facade.json"),
        json!({ "clis": { "claude": { "type": "claude", "program": test_binaries().fakecli } } })
            .to_string(),
    )
    .unwrap();
    let started = home
        .command(&test_binaries().facade)
        .env("FAKECLI_LOOK", "claude")
        .env("FAKECLI_SESSION", FIRST)
        .env("FAKECLI_STATUS", "1")
        .env("FAKECLI_TURN_MS", "120000")
        .args(["start", "-d", "--name", "worker", "claude"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(started.status.success(), "{}", stderr(&started));
    assert!(records_session(home, "worker", Some(FIRST)));
    assert!(wait_until(LOADED_TIMEOUT, || home
        .list_state("worker")
        .as_deref()
        == Some("Idle")));
    let table = home.list_table();
    assert_eq!(
        table.cell(table.row("Name", "worker").unwrap(), "Session"),
        "-"
    );
}

/// DAPI-17: The first accepted message fills the native name during a long first turn.
#[test]
fn dapi_17_the_first_accepted_message_fills_the_name_before_the_turn_ends() {
    let home = TestHome::new("session-name-first-message");
    start_without_a_session_name(&home);
    let name = "📨 Message m1 from command line";
    home.save_claude_session(FIRST, name);
    let before = inspected_agent(&home, "worker");
    assert!(before["session_name"].is_null(), "{before}");
    home.run_facade_ok(&["send", "-w", "worker", "Keep the first turn open"]);

    assert!(wait_until(LOADED_TIMEOUT, || {
        let agent = inspected_agent(&home, "worker");
        agent["said"]["text"].is_string()
            && agent["state"] == "working"
            && agent["session_name"] == name
    }));
    let table = home.list_table();
    assert_eq!(
        table.cell(table.row("Name", "worker").unwrap(), "Session"),
        name
    );
}

/// DAPI-17: An Error fills the native name even when there is no recorded submission or turn end.
#[test]
fn dapi_17_entering_error_fills_the_missing_name() {
    let home = TestHome::new("session-name-error");
    start_without_a_session_name(&home);
    let name = "Native error session";
    home.save_claude_session(FIRST, name);
    let before = inspected_agent(&home, "worker");
    assert!(before["session_name"].is_null(), "{before}");
    home.run_facade_ok(&[
        "type",
        "worker",
        "/fake error Request failed",
        "-k",
        "Enter",
    ]);

    assert!(wait_until(LOADED_TIMEOUT, || {
        let agent = inspected_agent(&home, "worker");
        agent["state"] == "error" && agent["said"].is_null() && agent["session_name"] == name
    }));
    let table = home.list_table();
    assert_eq!(
        table.cell(table.row("Name", "worker").unwrap(), "Session"),
        name
    );
}

#[test]
fn dapi_17_claude_and_pi_show_current_native_names_through_resume() {
    for (cli, resume_flag, ended_state, status_state) in [
        ("claude", "--resume", "Ended", "Ended (stopped by Shell)"),
        ("pi", "--session", "Ended", "Ended (code 0)"),
    ] {
        let home = TestHome::new("native-session-name");
        std::fs::write(
            home.path.join("facade.json"),
            json!({ "clis": { (cli): { "type": cli, "program": test_binaries().fakecli } } })
                .to_string(),
        )
        .unwrap();
        let project = facade_base::files::real_path(&home.project).unwrap();
        let user = home.user_home();
        let history = if cli == "claude" {
            let folder: String = project
                .to_string_lossy()
                .chars()
                .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
                .collect();
            user.join(".claude/projects").join(folder)
        } else {
            let folder = project.to_string_lossy();
            let folder = folder.strip_prefix(['/', '\\']).unwrap_or(&folder);
            user.join(".pi/agent/sessions")
                .join(format!("--{}--", folder.replace(['/', '\\', ':'], "-")))
        };
        std::fs::create_dir_all(&history).unwrap();
        let timestamp = "2026-11-21T00:00:00.000Z";
        let prompt_record = |session, id, parent: Option<&str>, prompt| {
            if cli == "claude" {
                json!({
                    "type": "user", "sessionId": session, "cwd": project,
                    "message": { "role": "user", "content": prompt },
                })
            } else {
                json!({
                    "type": "message", "id": id, "parentId": parent, "timestamp": timestamp,
                    "message": { "role": "user", "content": [{ "type": "text", "text": prompt }] },
                })
            }
        };
        let transcript = |id, prompt| {
            let mut file = if cli == "claude" {
                std::fs::File::create(history.join(format!("{id}.jsonl"))).unwrap()
            } else {
                let path = history.join(format!("{timestamp}_{id}.jsonl").replace(':', "-"));
                let mut file = std::fs::File::create(path).unwrap();
                let header = json!({
                    "type": "session", "version": 3, "id": id, "timestamp": timestamp, "cwd": project,
                });
                writeln!(file, "{header}").unwrap();
                file
            };
            let record = prompt_record(id, "00000001", None, prompt);
            writeln!(file, "{record}").unwrap();
            file
        };
        let mut history = transcript(FIRST, "what is 2+2");
        let mut unnamed_history = transcript(SECOND, "");
        let _connection = connect(&home);
        let (first_ref, empty_ref) = (&FIRST[..8], &SECOND[..8]);
        let resume_cell = |reference, state, label| {
            let text = home.run_facade_ok(&["resume", "--local"]);
            let table = Table::parse(&text);
            let row = table
                .row("Reference", reference)
                .unwrap_or_else(|| panic!("{cli}: {text}"));
            assert_eq!(table.cell(row, "State"), state, "{cli}: {text}");
            assert_eq!(table.cell(row, "Session"), label, "{cli}: {text}");
        };
        resume_cell(first_ref, "Saved", "what is 2+2");
        resume_cell(empty_ref, "Saved", "-");

        let text = "x".repeat(32 * 1024);
        let grow = |file: &mut std::fs::File, indices: std::ops::Range<u32>| {
            for index in indices {
                let record = if cli == "claude" {
                    json!({ "type": "assistant", "sessionId": FIRST,
                            "message": { "role": "assistant", "content": text } })
                } else {
                    json!({ "type": "message", "id": format!("{index:08x}"),
                            "parentId": format!("{:08x}", index - 1), "timestamp": timestamp,
                            "message": { "role": "assistant",
                                "content": [{ "type": "text", "text": text }] } })
                };
                writeln!(file, "{record}").unwrap();
            }
        };
        let rename = |file: &mut std::fs::File, index: u32, name| {
            let record = if cli == "claude" {
                json!({ "type": "custom-title", "sessionId": FIRST, "customTitle": name })
            } else {
                json!({ "type": "session_info", "id": format!("{index:08x}"),
                        "parentId": format!("{:08x}", index - 1), "timestamp": timestamp, "name": name })
            };
            writeln!(file, "{record}").unwrap();
        };
        // Both rename records end up after the former 1 MiB head and before its 64 KiB tail.
        grow(&mut history, 2..35);
        rename(&mut history, 35, "First native name");
        grow(&mut history, 36..39);
        resume_cell(first_ref, "Saved", "First native name");

        let start_session = |reference, session, args: &str| {
            let args = home.folder().join(args);
            let outcome = home
                .command(&test_binaries().facade)
                .env("FAKECLI_ARGS", &args)
                .env("FAKECLI_STATUS", "1")
                .args(["resume", "-d", reference])
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert!(outcome.status.success(), "{cli}: {}", stderr(&outcome));
            let words = recorded_cli_args(&args);
            assert!(
                words.windows(2).any(|pair| pair == [resume_flag, session]),
                "{words:?}"
            );
        };
        start_session(first_ref, FIRST, "saved-args");
        let active = home.list_table();
        let row = active
            .row("CLI", cli)
            .unwrap_or_else(|| panic!("{active:?}"));
        let reference = active.cell(row, "Reference").to_string();
        // The record's name follows the CLI's at the session's capture and each turn end
        // (DAPI-17), so a check waits for it.
        let list_cell = |reference, label| {
            let cell = || {
                let table = home.list_table();
                let row = table
                    .row("Reference", reference)
                    .unwrap_or_else(|| panic!("{cli}: {table:?}"));
                table.cell(row, "Session").to_string()
            };
            wait_until(LOADED_TIMEOUT, || cell() == label);
            assert_eq!(cell(), label, "{cli}");
        };
        let end_a_turn = |reference: &str| {
            home.run_facade_ok(&["type", reference, "next", "--enter"]);
        };
        let status = |reference, label, value| {
            let text = home.run_facade_ok(&["status", reference]);
            assert_eq!(status_field(&text, label), Some(value), "{cli}: {text}");
        };
        // `Session` names the session as `list` and `resume` do; `Session ID` is the CLI's own ID.
        let session = |reference, name, id| {
            let text = home.run_facade_ok(&["status", reference]);
            assert_eq!(
                ["Session", "Session ID", "Title"].map(|label| status_field(&text, label)),
                [Some(name), Some(id), None],
                "{cli}: {text}"
            );
        };
        list_cell(&reference, "First native name");
        assert!(
            wait_for_screen_text(&home, &reference, "❯"),
            "{cli}: {}",
            home.screen(&reference)
        );
        assert_eq!(inspected_agent(&home, &reference)["process"], "running");
        session(&reference, "First native name", FIRST);
        assert!(
            Table::parse(&home.run_facade_ok(&["resume", "--local"]))
                .row("Reference", first_ref)
                .is_none()
        );

        rename(&mut history, 39, "Latest native name");
        end_a_turn(&reference);
        list_cell(&reference, "Latest native name");
        grow(&mut history, 40..43);
        list_cell(&reference, "Latest native name");

        if cli == "claude" {
            home.run_facade_ok(&["stop", &reference]);
        } else {
            home.run_facade_ok(&["type", &reference, "--key", "Ctrl+D"]);
        }
        assert!(wait_until(LOADED_TIMEOUT, || inspected_agent(
            &home, &reference
        )["process"]
            == "ended"));
        assert!(home.list_table().row("Reference", &reference).is_none());
        resume_cell(&reference, ended_state, "Latest native name");
        status(&reference, "State", status_state);
        session(&reference, "Latest native name", FIRST);

        start_session(&reference, FIRST, "ended-args");
        list_cell(&reference, "Latest native name");
        session(&reference, "Latest native name", FIRST);

        start_session(empty_ref, SECOND, "unnamed-args");
        let active = home.list_table();
        let unnamed = active
            .column("Reference")
            .into_iter()
            .find(|other| *other != reference)
            .unwrap_or_else(|| panic!("{cli}: {active:?}"));
        list_cell(unnamed, "-");
        session(unnamed, "-", SECOND);
        let preview = "First unnamed prompt";
        let record = prompt_record(SECOND, "00000002", Some("00000001"), preview);
        writeln!(unnamed_history, "{record}").unwrap();
        end_a_turn(unnamed);
        list_cell(unnamed, preview);
        session(unnamed, preview, SECOND);
    }
}

/// A `Saved` row's `Reference` selects its session alone among every saved session of the folder,
/// the ones managed agents use included: a prefix one of them shares gives the full ID, and an
/// unshared one stays eight characters. Either value, copied into `facade resume -d`, resumes
/// that session, and no managed session is listed twice.
#[test]
fn life_26_start_49_a_saved_row_s_reference_resumes_its_session_where_managed_sessions_share_its_prefix()
 {
    const VISIBLE: &str = "c0ffee00-2bae-4a45-b193-a5664c198261";
    const ENDED: &str = "c0ffee00-2bae-4a45-b193-a5664c198262";
    const RUNNING: &str = "c0ffee00-2bae-4a45-b193-a5664c198263";
    let home = TestHome::new("saved-reference");
    std::fs::write(
        home.path.join("facade.json"),
        json!({ "clis": { "claude": { "type": "claude", "program": test_binaries().fakecli } } })
            .to_string(),
    )
    .unwrap();
    for (session, prompt) in [
        (VISIBLE, "the visible conversation"),
        (ENDED, "the ended agent's conversation"),
        (RUNNING, "the running agent's conversation"),
        (FIRST, "the unique conversation"),
    ] {
        home.save_claude_session(session, prompt);
    }
    let _connection = connect(&home);
    let resume_in_background = |reference: &str, session: &str, args: &str| {
        let args = home.folder().join(args);
        let outcome = home
            .command(&test_binaries().facade)
            .env("FAKECLI_ARGS", &args)
            .args(["resume", "-d", reference])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            outcome.status.success(),
            "facade resume -d {reference}: {}",
            stderr(&outcome)
        );
        let words = recorded_cli_args(&args);
        assert!(
            words.windows(2).any(|pair| pair == ["--resume", session]),
            "facade resume -d {reference}: {words:?}"
        );
    };
    resume_in_background(ENDED, ENDED, "ended.args");
    resume_in_background(RUNNING, RUNNING, "running.args");
    // DAPI-17: The CLI can write its argv before Facade learns its session name.
    let agent = |label| {
        let mut reference = None;
        assert!(
            wait_until(LOADED_TIMEOUT, || {
                let active = home.list_table();
                reference = active
                    .row("Session", label)
                    .map(|row| active.cell(row, "Reference").to_string());
                reference.is_some()
            }),
            "{label}: {:?}",
            home.list_table()
        );
        reference.unwrap()
    };
    let (ended, running) = (
        agent("the ended agent's conversation"),
        agent("the running agent's conversation"),
    );
    home.run_facade_ok(&["stop", &ended]);
    assert!(wait_until(LOADED_TIMEOUT, || inspected_agent(
        &home, &ended
    )["process"]
        == "ended"));
    assert_eq!(inspected_agent(&home, &running)["process"], "running");

    let text = home.run_facade_ok(&["resume", "--local"]);
    let table = Table::parse(&text);
    let mut rows: Vec<_> = table
        .rows
        .iter()
        .map(|row| {
            [
                table.cell(row, "Session"),
                table.cell(row, "State"),
                table.cell(row, "Reference"),
            ]
        })
        .collect();
    rows.sort();
    assert_eq!(
        rows,
        [
            ["the ended agent's conversation", "Ended", ended.as_str()],
            ["the unique conversation", "Saved", &FIRST[..8]],
            ["the visible conversation", "Saved", VISIBLE],
        ],
        "{text}"
    );
    for (label, session, args) in [
        ("the visible conversation", VISIBLE, "visible.args"),
        ("the unique conversation", FIRST, "unique.args"),
    ] {
        let row = table.row("Session", label).unwrap();
        resume_in_background(table.cell(row, "Reference"), session, args);
    }
}

/// The session ID of an ended agent, in full or qualified by its CLI, resumes that agent, as its
/// reference does. It does not start a second agent from the CLI's saved session.
#[test]
fn life_26_start_49_an_ended_agent_s_session_id_resumes_that_agent() {
    let home = TestHome::new("resume-session-id");
    std::fs::write(
        home.path.join("facade.json"),
        json!({ "clis": { "claude": { "type": "claude", "program": test_binaries().fakecli } } })
            .to_string(),
    )
    .unwrap();
    home.save_claude_session(FIRST, "the ended agent's conversation");
    let _connection = connect(&home);
    let resume = |reference: &str| {
        let outcome = home.run_facade(&["resume", "-d", reference]);
        assert!(
            outcome.status.success(),
            "facade resume -d {reference}: {}",
            stderr(&outcome)
        );
        stdout(&outcome)
    };
    let started = resume(FIRST);
    assert!(started.contains("from a saved claude session"), "{started}");
    let agents = home.agents();
    assert_eq!(agents.len(), 1, "{agents:?}");
    let address = agents[0]["address"].as_str().unwrap().to_owned();
    let name = agents[0]["name"].as_str().unwrap().to_owned();
    for reference in [FIRST.to_string(), format!("claude:{FIRST}")] {
        home.run_facade_ok(&["stop", &address]);
        assert!(wait_until(LOADED_TIMEOUT, || inspected_agent(
            &home, &address
        )["process"]
            == "ended"));
        assert_eq!(
            resume(&reference),
            format!("Resumed {name} ({address}) in the background.\n"),
            "{reference}"
        );
        assert_eq!(home.agents().len(), 1, "{reference} started no other agent");
        assert_eq!(inspected_agent(&home, &address)["session"], FIRST);
    }
}
