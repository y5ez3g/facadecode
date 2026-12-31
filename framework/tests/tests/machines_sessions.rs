//! When connections between machines open, stay open or close, and what `list_agents`,
//! `facade status` and `facade resume` report when a machine stops responding.

use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

use facade_base::files::real_path;
use facade_base::process::ProcessIdentity;
use facade_scenarios::notices::{inbox_notices, says_blocked, says_ended};
use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

#[test]
fn dapi_13_38_cold_roster_and_local_lists_never_use_a_saved_ssh_route() {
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
fn dapi_13_life_11_net_7_reachable_list_and_stop_query_awake_peers_without_waking_sleeping_ones() {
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
        stopped_error.starts_with(
            "Error: Could not stop agents on gpu. Could not connect to gpu at gpu: SSH \
             authentication failed."
        ) && stopped_error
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

/// A machine whose SSH never answers cannot hold list_agents past its time: the machines that
/// answered are listed, and the silent one says why.
#[cfg(unix)]
#[test]
fn mcp_9_list_agents_answers_in_time_when_a_machine_never_answers() {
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

/// The daemon makes the folder of its shared SSH connections when it dials, makes it again after
/// the system cleaned `/tmp`, and removes it when it exits.
#[cfg(unix)]
#[test]
fn net_58_a_saved_connection_survives_a_cleaned_tmp_and_leaves_no_folder() {
    let local = TestHome::new("control-laptop");
    let remote = TestHome::new("control-devbox");
    install_machine_ssh(
        &[("laptop", &local), ("devbox", &remote)],
        &test_binaries().facade,
    );
    name_machine(&local, "laptop");
    let remote_id = name_machine(&remote, "devbox");
    let socket = local.daemon_socket();
    let key = socket.file_stem().unwrap().to_str().unwrap();
    let folder = socket.with_file_name(key.replace("daemon-", "ssh-"));
    assert!(!folder.exists(), "the daemon has dialed no machine");

    add_saved(&local, "devbox", &remote);
    for _ in 0..2 {
        // The next command dials the saved connection again.
        remote.kill_home_processes();
        assert!(
            wait_until(LOADED_TIMEOUT, || machine_json(&local, &remote_id)
                .is_some_and(|row| row["state"] != "online")),
            "devbox still looks connected"
        );
        let _ = std::fs::remove_dir(&folder);
        local.run_facade_ok(&["list", "--machine", "devbox"]);
        assert!(folder.is_dir(), "{}", local.daemon_log());
    }

    let daemon = process_identity(local.daemon_pid().expect("local daemon"));
    send_signal(daemon.pid as i32, libc::SIGTERM);
    assert!(wait_until(LOADED_TIMEOUT, || !alive(&daemon)));
    assert!(!folder.exists(), "{}", local.daemon_log());
}

#[test]
fn net_16_34_a_foreground_connection_keeps_both_daemons_awake_until_it_closes() {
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
fn net_1_16_a_saved_watch_keeps_ssh_open_until_detach_and_idle_dials_nothing() {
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

/// LIFE-2, NET-27, DAPI-19. Existing and new watches show selectable addresses after a
/// remote rename or name collision, even when the affected agent records have not changed.
#[test]
fn dapi_19_agent_watches_refresh_addresses_after_a_machine_rename_or_collision() {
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
fn dapi_19_net_55_an_idle_route_syncs_active_and_ended_agent_records() {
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
        Self::open_with(name, &[])
    }

    /// The daemons start with `env` added.
    fn open_with(name: &str, env: &[(&str, &str)]) -> Self {
        let b = TestHome::new(&format!("{name}-laptop"));
        let a = TestHome::new(&format!("{name}-devbox"));
        install_machine_ssh(&[("laptop", &b), ("devbox", &a)], &test_binaries().facade);
        for home in [&b, &a] {
            home.start_facade_with(env);
        }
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
fn net_16_a_machine_table_sync_gives_an_idle_machine_and_its_session_30_seconds_again() {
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
fn life_39_net_19_20_an_idle_on_demand_session_and_idle_daemons_end_on_time() {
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
fn life_39_an_editor_keeps_its_daemon_while_an_idle_on_demand_session_closes() {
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

/// Lets devbox start the fake CLI, with `env` added, for an agent on laptop.
fn configure_remote_fake(home: &TestHome, env: &[(&str, &str)]) {
    let mut fake = json!({ "FAKECLI_STATUS": "1", "FAKECLI_LOG": home.fake_log });
    for (name, value) in env {
        fake[name] = json!(value);
    }
    std::fs::write(
        home.path.join("facade.json"),
        json!({ "clis": { "fake": { "command": test_binaries().fakecli, "env": fake } } })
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

/// With connections saved both ways, notices sent after the idle session closed open a new one,
/// as a send does, and arrive.
#[test]
fn net_32_background_notices_open_a_saved_connection_after_the_idle_close() {
    let machines = OnDemand::open("notice-dial");
    add_saved(&machines.a, "laptop", &machines.b);
    configure_remote_fake(&machines.a, &[]);
    let creator = machines.b.start_fake("creator");
    let mut caller = McpTestClient::open_configured(&machines.b, &creator.id);
    let child = start_remote_child(&mut caller, &machines, "child");
    let leaver = start_remote_child(&mut caller, &machines, "leaver");
    wait_for_idle_close(&machines);

    block_for_permission(&machines.a, &child);
    let mut notices = Vec::new();
    assert!(
        wait_until(secs(30) + LOADED_TIMEOUT, || {
            notices = inbox_notices(&mut caller);
            notices.iter().any(|text| {
                says_blocked(
                    text,
                    &format!("{}@devbox", child["agent_id"].as_str().unwrap()),
                )
            })
        }),
        "no wait notice: {notices:?}\n{}",
        machines.a.daemon_log()
    );

    wait_for_idle_close(&machines);
    submit_to(&machines.a, &leaver, "/fake exit 0");
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            notices = inbox_notices(&mut caller);
            notices.len() == 2
                && says_ended(
                    &notices[1],
                    &format!("{}@devbox", leaver["agent_id"].as_str().unwrap()),
                )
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
fn net_32_a_one_way_notice_without_a_connection_is_dropped_and_logged_once() {
    let machines = OnDemand::open("notice-drop");
    configure_remote_fake(&machines.a, &[]);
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
    assert!(inbox_notices(&mut caller).is_empty());
}

/// NET-18. Nothing holds a connection while an answer is awaited over it: it stays open for longer than
/// anything takes. Only laptop can open the connection here. A CLI on devbox takes 45 seconds to start:
/// its first message still goes in. The creator on laptop hears of another agent's question, of the
/// end, and gets a late reply.
#[test]
fn net_18_a_slow_remote_start_gets_its_message_and_its_creator_the_notices_over_one_connection() {
    let machines = OnDemand::open_with("slow-start", &[SHIPPED_SESSION_IDLE]);
    let worker = machines.a.start_named_fake("worker", &[]);
    configure_remote_fake(
        &machines.a,
        &[
            ("FAKECLI_STATUS_DELAY_MS", "45000"),
            // A CLI that keeps drawing gets more than 30 seconds to start (START-44).
            ("FAKECLI_REDRAW", "1"),
        ],
    );
    let creator = machines.b.start_fake("creator");
    let mut caller = McpTestClient::open_configured(&machines.b, &creator.id);
    let mut waiting = machines
        .b
        .command(&test_binaries().facade)
        .args(["send", "-r", "-t", "120"])
        .args([&format!("{}@devbox", worker.id), "Run the tests and reply"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut start = |name: &str, prompt: Option<&str>| {
        let mut args = json!({
            "cli": "fake", "name": name, "machine": machines.a_id, "folder": machines.a.project,
        });
        if let Some(prompt) = prompt {
            args["prompt"] = json!(prompt);
        }
        let started = caller.call("start_agent", args);
        assert_eq!(started["status"], "success", "{started}");
        started["data"]["id"].as_str().unwrap().to_owned()
    };
    let began = Instant::now();
    let slow = start("slow", Some("first task"));
    let asks = start("asks", None);
    assert!(wait_for_screen_text(&machines.a, &asks, "❯"));
    submit(&machines.a, &asks, "/fake block permission May I run it?");

    let typed = || {
        let messages = machines.a.submitted_messages();
        messages
            .iter()
            .filter(|text| text.contains("first task"))
            .count()
    };
    assert!(
        wait_until(secs(45) + LOADED_TIMEOUT, || typed() > 0),
        "{}",
        machines.a.daemon_log()
    );
    assert!(began.elapsed() >= secs(44), "{:?}", began.elapsed());
    // The question is reported 30 seconds after it opened: before the end, however slow the starts are.
    assert!(wait_until(LOADED_TIMEOUT, || !inbox_notices(&mut caller).is_empty()));
    submit(&machines.a, &slow, "/fake exit 3");
    let mut told = Vec::new();
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            told = inbox_notices(&mut caller);
            told.len() >= 2
        }),
        "{told:?}\n{}",
        machines.a.daemon_log()
    );
    assert!(
        told.len() == 2 && says_blocked(&told[0], &asks) && says_ended(&told[1], &slow),
        "{told:?}"
    );
    assert_eq!(typed(), 1);

    let mut receiver = McpTestClient::open_configured(&machines.a, &worker.id);
    let inbox = receiver.call("read_messages", json!({ "last": 1 }));
    let original = &inbox["data"]["messages"][0];
    let sent = receiver.call(
        "send_message",
        json!({ "to": original["from"], "reply_to": original["id"], "text": "Tests passed" }),
    );
    assert_eq!(sent["data"]["delivery"], "returned_to_request", "{sent}");
    if !wait_until(secs(10), || waiting.try_wait().unwrap().is_some()) {
        let _ = waiting.kill();
    }
    let output = waiting.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(output.stdout, b"Tests passed\n");
    assert!(machines.session_open(), "one connection served all of it");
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
fn net_26_status_lists_other_machines_when_one_session_stops_answering() {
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
fn life_23_net_26_resume_lists_other_machines_when_one_session_stops_answering() {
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
