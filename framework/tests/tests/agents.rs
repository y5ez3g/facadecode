//! Agent startup, IDs, names, stopping, and removal.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use facade_scenarios::serde_json::json;
use facade_scenarios::*;

#[test]
fn remove_ends_a_running_agent_first_and_removes_an_ended_one() {
    let home = TestHome::new("remove");
    let worker = home.start_fake("worker");
    let ended = home.start_fake("ended");
    let mut wire = DaemonTestClient::open(&home);
    wire.hello("terminal", DAEMON_API_VERSIONS, json!({}));
    // Removing a running agent must stop it before removing its record.
    let removed = wire.call("agent.remove", json!({ "target": worker.id }));
    assert!(removed["error"].is_null(), "{removed}");
    assert!(!alive(&worker.process), "the removed agent must stop");
    assert!(
        home.listed_agent("worker").is_none(),
        "the removed agent must not be listed"
    );
    // An ended agent can be removed immediately. The list shows running agents alone; the agents
    // topic keeps the ended record.
    let stopped = wire.call_ok(
        "agent.stop",
        json!({ "selection": { "kind": "targets", "targets": [ended.id] } }),
    );
    assert_eq!(stopped["items"][0]["status"], "stopped", "{stopped}");
    assert!(
        wait_until(secs(10), || home
            .agent_record(&ended.id)
            .is_some_and(|record| record["process"] == "ended")),
        "the agent did not end"
    );
    wire.call_ok("agent.remove", json!({ "target": ended.id }));
    assert!(home.agent_record(&ended.id).is_none());
    assert_eq!(
        error_reason(&wire.call("agent.remove", json!({ "target": ended.id }))),
        "not_found"
    );
}

/// Removing an agent stops its process group, including a leader and subprocess that ignore SIGHUP.
#[cfg(unix)]
#[test]
fn remove_terminates_the_agent_process_group() {
    let home = TestHome::new("descendants");
    let mut wire = connect(&home);
    let child = start_script(
        &mut wire,
        &home,
        "parent",
        "sh -c 'trap \"\" HUP; echo $(cat /proc/$$/winpid 2>/dev/null || echo $$) > child-pid; exec sleep 60' & echo READY; wait",
    );
    let stubborn = start_script(
        &mut wire,
        &home,
        "stubborn",
        "trap '' HUP; echo $(cat /proc/$$/winpid 2>/dev/null || echo $$) > leader-pid; echo READY; while :; do sleep 1; done",
    );
    assert!(
        wait_for_screen_text(&home, &child, "READY")
            && wait_for_screen_text(&home, &stubborn, "READY")
    );
    // The background process may write its PID after READY appears.
    let pid_in = |file: &str| -> i32 {
        let path = home.project.join(file);
        assert!(
            wait_until(secs(10), || std::fs::read_to_string(&path)
                .is_ok_and(|pid| pid.ends_with('\n'))),
            "no {file}"
        );
        std::fs::read_to_string(&path)
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    };
    let (child_pid, leader_pid) = (pid_in("child-pid"), pid_in("leader-pid"));
    let leader_pid_process = process_identity(leader_pid);
    let child_pid_process = process_identity(child_pid);
    home.remove_agent(&child);
    home.remove_agent(&stubborn);
    assert!(
        wait_until(secs(6), || !alive(&child_pid_process)),
        "subprocess {child_pid} is still running after removal"
    );
    assert!(
        !alive(&leader_pid_process),
        "process group leader {leader_pid} is still running after the remove response"
    );
    assert!(home.agents().is_empty());
}

/// Stop must respond with the recorded exit after the agent ends. A stop finds running agents
/// alone, so a stop of an agent that had ended fails and says it ended.
#[test]
fn stop_returns_process_exit() {
    let home = TestHome::new("stopexit");
    home.start_fake("w1");
    let mut wire = connect(&home);
    let selection = json!({ "selection": { "kind": "targets", "targets": ["w1"] } });
    let stopped = wire.call_ok("agent.stop", selection.clone());
    let items = stopped["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{stopped}");
    assert_eq!(items[0]["status"], "stopped", "{stopped}");
    let exit = &items[0]["exit"];
    // A hang-up ends the CLI by SIGHUP on Unix; on Windows the console's closing ends it with
    // 0xC000013A, a code.
    #[cfg(unix)]
    let ended = exit["signal"] == "SIGHUP";
    #[cfg(windows)]
    let ended = exit["code"] == json!(0xC000013A_u32 as i32);
    assert!(ended && exit["at"].is_string(), "{stopped}");
    let again = wire.call_ok("agent.stop", selection);
    assert_eq!(again["items"][0]["status"], "failed", "{again}");
    assert_eq!(
        again["items"][0]["error"]["data"]["reason"], "ended",
        "{again}"
    );
}

/// Concurrent starts use distinct default names while unused suggestions remain: a default name
/// avoids those of the running agents.
#[test]
fn concurrent_starts_reserve_unused_default_names() {
    const STARTS: usize = 40;
    const STARTUP_SLOTS: usize = 32;
    // START-63: Queued starts wait for a slot to open. The silent shell can hold a slot
    // for the 30-second startup window (START-44), then the queued launch needs time to reply.
    const RESPONSE_MARGIN: Duration = Duration::from_secs(10);
    const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30).saturating_add(RESPONSE_MARGIN);

    let home = TestHome::new("names40");
    let mut wire = connect(&home);
    let args = json!({
        "cli": home.shell_cli(), "args": ["-c", "sleep 60"], "folder": home.project,
        "size": { "cols": 80, "rows": 24 },
    });
    let asked: Vec<_> = (0..STARTS)
        .map(|_| {
            let deadline = Instant::now() + RESPONSE_TIMEOUT;
            let id = wire.send("call", json!({ "op": "agent.start", "args": args }));
            (id, deadline)
        })
        .collect();
    let mut queued = 0;
    let names: Vec<String> = asked
        .iter()
        .map(|&(id, deadline)| {
            let (response, was_queued) = wire
                .wait_for_start_response_until(id, deadline)
                .unwrap_or_else(|| {
                    panic!("no response to start {id} within {RESPONSE_TIMEOUT:?} of sending")
                });
            queued += usize::from(was_queued);
            response["result"]["agent"]["name"]
                .as_str()
                .unwrap_or_else(|| panic!("{response}"))
                .to_string()
        })
        .collect();
    assert_eq!(
        queued,
        STARTS - STARTUP_SLOTS,
        "each queued start must receive its notice before its response: {:?}",
        wire.start_notices()
    );
    assert_eq!(
        names.iter().collect::<HashSet<_>>().len(),
        names.len(),
        "{names:?}"
    );
}

/// Agent numbering continues after a restart in the same Facade home.
#[test]
fn agent_numbers_continue_after_restart() {
    let home = TestHome::new("renumber");
    assert_eq!(home.start_fake("w1").id, "a1");
    home.kill_home_processes();
    assert_eq!(home.start_fake("w2").id, "a2");
}

#[cfg(unix)]
#[test]
fn stop_sends_sigkill_after_the_kill_delay() {
    let home = TestHome::new("stubborn");
    // The shell and its sleep subprocesses ignore SIGHUP.
    let started = home.run_facade_ok(&[
        "start",
        "-d",
        "--name",
        "stubborn",
        home.shell_cli(),
        "-c",
        "trap '' HUP; echo ready; while :; do sleep 1; done",
    ]);
    let TestAgent {
        pid,
        process: pid_process,
        ..
    } = home.started_agent(&started);
    assert!(
        wait_until(secs(30), || home.screen("stubborn").contains("ready")),
        "{}",
        home.screen("stubborn")
    );
    // This agent keeps running after SIGHUP. Wait for SIGKILL after the Shell receives admission.
    let asked = std::time::Instant::now();
    home.run_facade_ok(&["stop", "stubborn"]);
    assert!(
        wait_until(secs(5), || !alive(&pid_process)),
        "its process {pid} still runs"
    );
    assert!(
        asked.elapsed() >= std::time::Duration::from_millis(2500),
        "the agent ended before the SIGKILL delay"
    );
    assert!(
        wait_until(secs(5), || home.agent_from_watch("stubborn").is_some_and(
            |record| record["process"] == "ended" && record["exit"]["signal"] == "SIGKILL"
        )),
        "{:?}",
        home.agent_from_watch("stubborn")
    );
}

/// A stop hangs up, closing the CLI's console, and ends the CLI and every process it started once 3
/// seconds pass, whichever of them holds the closing up or never sees it: here the CLI's handler
/// holds the closing up, and its child runs outside any console, which only ending the CLI's job
/// ends.
#[cfg(windows)]
#[test]
fn a_stop_ends_a_cli_that_holds_its_console_s_closing_up_and_its_children_at_3_seconds() {
    let home = TestHome::new("stubborn");
    let child_pid = home.folder().join("child-pid");
    let agent = home.start_named_fake(
        "stubborn",
        &[("FAKECLI_IGNORE_CLOSE", &child_pid.display().to_string())],
    );
    let mut child = None;
    assert!(
        wait_until(secs(30), || {
            child = std::fs::read_to_string(&child_pid)
                .ok()
                .and_then(|pid| pid.trim().parse::<i32>().ok());
            child.is_some()
        }),
        "the CLI reported no child PID: {}",
        home.screen("stubborn")
    );
    let child = child.unwrap();
    let child_process = process_identity(child);
    assert!(alive(&child_process), "the child {child} does not run");
    let asked = std::time::Instant::now();
    home.run_facade_ok(&["stop", "stubborn"]);
    assert!(
        wait_until(secs(5), || !alive(&agent.process)),
        "the CLI {} still runs",
        agent.pid
    );
    assert!(
        asked.elapsed() >= std::time::Duration::from_millis(2500),
        "the CLI ended before the kill delay"
    );
    assert!(
        wait_until(secs(5), || !alive(&child_process)),
        "its child {child} still runs"
    );
    assert!(
        wait_until(secs(5), || home.agent_from_watch("stubborn").is_some_and(
            |record| record["process"] == "ended" && record["exit"]["code"].is_number()
        )),
        "{:?}",
        home.agent_from_watch("stubborn")
    );
}

#[test]
fn immediate_exit_is_recorded_with_exit_code() {
    let home = TestHome::new("quick");
    // An immediate exit must be recorded even if it arrives before the agent is listed.
    let sh = home.shell_cli();
    let started = home.run_facade_ok(&["start", "-d", "--name", "quick", sh, "-c", "exit 3"]);
    assert_eq!(started_id(&started), "a1", "{started}");
    assert!(
        wait_until(secs(10), || home.agent_from_watch("quick").is_some_and(
            |record| record["process"] == "ended" && record["exit"]["code"] == 3
        )),
        "{:?}",
        home.agent_from_watch("quick")
    );
    let record = home.agent_from_watch("quick").expect("recorded");
    assert!(
        record["exit"]["at"]
            .as_str()
            .is_some_and(|at| at.ends_with('Z'))
            && record["exit"].get("signal").is_none(),
        "{record}"
    );
    // The list shows running agents alone; inspect shows the ended one with its exit.
    assert_eq!(home.list_state("quick"), None);
    let inspected = home.run_facade_ok(&["status", "quick"]);
    assert!(
        inspected
            .lines()
            .any(|line| line.starts_with("State ") && line[5..].trim() == "Ended (code 3)"),
        "{inspected}"
    );
}

#[test]
fn blank_names_get_defaults_and_supplied_names_are_trimmed() {
    let home = TestHome::new("names");
    let sh = home.shell_cli();
    home.run_facade_ok(&["start", "-d", sh, "-c", "sleep 60"]);
    home.run_facade_ok(&["start", "-d", "--name", "", sh, "-c", "sleep 60"]);
    home.run_facade_ok(&["start", "-d", "--name", "   ", sh, "-c", "sleep 60"]);
    home.run_facade_ok(&["start", "-d", "--name", "  Bob  ", sh, "-c", "sleep 60"]);
    // In the order they started.
    let mut agents = home.agents();
    agents.sort_by_key(|agent| {
        agent["reference"]["agent_id"].as_str().unwrap_or_default()[1..]
            .parse::<u32>()
            .unwrap_or_default()
    });
    let names: Vec<&str> = agents
        .iter()
        .filter_map(|agent| agent["name"].as_str())
        .collect();
    assert_eq!(names.len(), 4, "{agents:?}");
    assert!(
        names[..3]
            .iter()
            .all(|name| !name.trim().is_empty() && name.trim() == *name),
        "{names:?}"
    );
    assert_eq!(names[3], "Bob");
    let record = &agents[0];
    assert!(
        record["created_at"]
            .as_str()
            .is_some_and(|at| at.len() == 24 && at.ends_with('Z')),
        "{record}"
    );
    assert!(
        record.get("exit").is_none(),
        "a running agent must have no exit: {record}"
    );
}

/// A name that reads as a number or an address is refused at a start and at a rename before
/// anything starts or changes: an agent number, a bare number, a command-line reply address, or an
/// agent and a machine. Names that only begin like one are names (LIFE-9, LIFE-19).
#[test]
fn names_that_read_as_a_number_or_an_address_are_refused() {
    let home = TestHome::new("refusednames");
    let sh = home.shell_cli();
    for name in ["c1x", "cat", "codex", "a5x", "m17"] {
        home.run_facade_ok(&["start", "-d", "--name", name, sh, "-c", "sleep 60"]);
    }
    let cat = home.listed_agent("cat").expect("the agent named cat");
    let address = cat["address"].as_str().expect("its address").to_owned();
    let (_, machine) = address.split_once('@').expect("a qualified address");
    let refusal = |name: &str| {
        format!("Facade Framework treats {name} as a number or an address. Choose a different name")
    };
    let own_address = format!("a1@{machine}");
    for (given, name) in [
        ("a5", "a5"),
        ("#a5", "#a5"),
        ("5", "5"),
        ("c174", "c174"),
        ("#c1", "#c1"),
        (" c1@gpu ", "c1@gpu"),
        (own_address.as_str(), own_address.as_str()),
        ("Nova@gpu", "Nova@gpu"),
    ] {
        let started = home.run_facade(&["start", "-d", "--name", given, sh, "-c", "sleep 60"]);
        let said = refusal(name);
        assert_eq!(
            (stdout(&started), stderr(&started), started.status.code()),
            (
                String::new(),
                format!("Error: Could not start {sh:?} on {machine}. {said}.\n"),
                Some(1)
            ),
            "start {given:?}"
        );
        let renamed = home.run_facade(&["rename", &address, given]);
        assert_eq!(
            (stdout(&renamed), stderr(&renamed), renamed.status.code()),
            (
                String::new(),
                format!("Error: {}\n", refusal(name)),
                Some(2)
            ),
            "rename {given:?}"
        );
    }
    let mut names: Vec<String> = home
        .agents()
        .iter()
        .filter_map(|agent| agent["name"].as_str().map(str::to_owned))
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["a5x", "c1x", "cat", "codex", "m17"],
        "nothing started or changed"
    );
    assert_eq!(
        home.run_facade_ok(&["rename", &address, "c2x"]),
        format!("Renamed \"cat\" to \"c2x\" ({address}).\n")
    );
}

/// Agent records name each CLI and working folder, so the store is readable only by the user.
#[cfg(unix)]
#[test]
fn the_agent_store_is_private_to_the_user() {
    use std::os::unix::fs::MetadataExt;
    let home = TestHome::new("privatestore");
    home.start_fake("w1");
    let framework = home.path.join("framework");
    assert_eq!(std::fs::metadata(&framework).unwrap().mode() & 0o777, 0o700);
    for file in ["facade.db", "facade.db-wal", "facade.db-shm"] {
        assert_eq!(
            std::fs::metadata(framework.join(file)).unwrap().mode() & 0o777,
            0o600,
            "{file}"
        );
    }
}

#[cfg(unix)]
#[test]
fn an_ended_cli_s_hangup_ignoring_descendant_runs_on_through_its_release_and_removal() {
    let home = TestHome::new("endedgroup");
    home.start_facade_with(&[]);
    let mut wire = connect(&home);
    let id = start_script(
        &mut wire,
        &home,
        "parent",
        "sh -c 'trap \"\" HUP; echo $(cat /proc/$$/winpid 2>/dev/null || echo $$) > descendant; exec sleep 600' & echo $(cat /proc/$$/winpid 2>/dev/null || echo $$) > leader; echo \
         READY; read line; exit 0",
    );
    assert!(wait_for_screen_text(&home, &id, "READY"));
    assert!(wait_until(secs(5), || std::fs::read_to_string(
        home.project.join("descendant")
    )
    .is_ok_and(|s| s.ends_with('\n'))));
    let pid: i32 = std::fs::read_to_string(home.project.join("descendant"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let descendant = process_identity(pid);
    let leader: u32 = std::fs::read_to_string(home.project.join("leader"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    type_raw(&mut wire, &id, "end\r");
    assert!(wait_until(secs(5), || home.agents()[0]["process"] == "ended"));
    assert!(
        wait_until(secs(5), || facade_base::unix_process::snapshot(leader)
            .unwrap()
            .is_none()),
        "the keeper reaps the ended leader"
    );
    assert!(
        alive(&descendant),
        "the descendant ignores the hangup, and an ordinary end sends no group signal"
    );
    home.remove_agent(&id);
    drop(wire);
    home.wait_for_idle_exit();
    assert!(
        alive(&descendant),
        "removing the ended record sends no group signal"
    );
    for log in [home.keeper_log(), home.daemon_log()] {
        assert!(
            !log.contains("sent SIGHUP") && !log.contains("sent SIGKILL"),
            "{log}"
        );
    }
    // This fixture owns the descendant and its FACADE_HOME; Facade Framework deliberately left it alone.
    kill_process(pid);
    assert!(wait_until(secs(5), || !alive(&descendant)));
}

/// START-65: while Facade Framework runs on Windows outside a desktop session, each start and resume
/// warns: the Shell on stderr with `Warning:` and `Tip:`, and `start_agent` in `warning` without
/// them. A debug daemon takes the reason from the test on any system.
#[test]
fn start_65_a_start_outside_the_desktop_warns() {
    let home = TestHome::new("outside-desktop");
    let clis: serde_json::Map<_, _> = facade_rules::rules()
        .expect("the built-in CLI rules")
        .iter()
        .filter(|rule| rule.cli != "fake")
        .map(|rule| (rule.cli.clone(), json!({ "enabled": false })))
        .collect();
    std::fs::write(
        home.path.join("facade.json"),
        json!({ "clis": clis }).to_string(),
    )
    .unwrap();
    home.start_facade_with(&[("FACADE_TEST_OUTSIDE_DESKTOP", "signed_out")]);
    let warned = |output: &std::process::Output| {
        let said = stderr(output);
        assert!(output.status.success(), "{said}");
        let receipt = stdout(output);
        let (_, machine) = started_ref(&receipt).rsplit_once('@').unwrap();
        let mut lines = said
            .lines()
            .skip_while(|line| !line.starts_with("Warning: "));
        let warning = lines
            .next()
            .unwrap_or_else(|| panic!("no warning in {said:?}"));
        assert_eq!(
            warning,
            format!(
                "Warning: Facade Framework on {machine} started while the Windows account running \
                 it was not signed in to the desktop. Some CLI programs or saved sign-ins may be \
                 unavailable."
            )
        );
        let tip = lines.next().unwrap_or_default();
        assert_eq!(
            tip,
            format!(
                "  Tip: Please sign in to the Windows desktop on {machine} using the account \
                 running Facade Framework. After the running agents on {machine} end, Facade \
                 Framework will try to use the desktop session on its next start."
            )
        );
    };
    let session = [("FAKECLI_SESSION", "65000000-0000-4000-8000-000000000065")];
    let start = |args: &[&str]| {
        let mut command = home.command(&test_binaries().facade);
        command
            .args(args)
            .envs(session)
            .stdin(std::process::Stdio::null());
        command.env("PATH", home.path_with_test_programs());
        command.output().unwrap()
    };
    warned(&start(&["start", "-d", "--name", "painter", "fake"]));
    assert!(
        wait_until(secs(10), || home
            .agent_from_watch("painter")
            .is_some_and(|agent| agent["session"] == session[0].1)),
        "the CLI reported no session"
    );
    home.run_facade_ok(&["stop", "painter"]);
    home.wait_for_agent_end("painter");
    warned(&start(&["resume", "-d", "painter"]));
    let boss = home.start_named_fake("boss", &[]);
    let mut mcp = McpTestClient::open(&home, &boss.id);
    let started = mcp.call("start_agent", json!({ "cli": "fake", "name": "helper" }));
    assert_eq!(started["status"], "success", "{started}");
    let (_, machine) = started["data"]["id"]
        .as_str()
        .unwrap()
        .rsplit_once('@')
        .unwrap();
    let given = started["data"]["warning"].as_str().expect("the warning");
    assert_eq!(
        given,
        format!(
            "Facade Framework on {machine} started while the Windows account running it was not \
             signed in to the desktop. Some CLI programs or saved sign-ins may be unavailable. \
             After that account signs in to the desktop and the running agents on {machine} end, \
             Facade Framework will try to use the desktop session on its next start."
        )
    );
}
