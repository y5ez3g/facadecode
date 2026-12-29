//! How machines advertise and recover routes through an intermediate machine. The scenarios also
//! check which machine a connection error identifies.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use facade_scenarios::serde_json::json;
use facade_scenarios::*;

/// Initial tables are acknowledged after machine hello. Later announcements are id-less.
#[test]
fn dapi_35_sec_39_initial_and_live_machine_advertisements_route_exact_calls() {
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
fn net_4_a_topology_publication_survives_a_daemon_crash_as_one_version() {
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
    let daemon = origin.daemon().unwrap();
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
    kill_process(daemon.pid as i32);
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
    kill_process(restarted.pid as i32);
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
fn net_4_sec_40_ensure_route_reopens_the_intermediates_saved_hop() {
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

/// NET-4. A peer that no longer knows a hop invalidates the remembered paths that need it.
#[test]
fn net_4_a_replaced_home_retires_only_its_broken_remembered_paths() {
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

/// A direct saved route supersedes two hops. The roster keeps saved login details as the route
/// changes, and an offline machine does not block a lookup among the reachable machines.
#[test]
fn net_3_15_three_machines_switch_routes_and_keep_saved_ssh_diagnostics() {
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
        stderr(&conflict).contains("Two running machines share the ID ")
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
fn net_15_sec_13_a_failed_first_hop_names_the_machine_and_the_machine_in_between() {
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
fn sec_13_a_saved_ssh_failure_hides_the_destination_and_repair_from_agent_lists() {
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

/// A first hop that needs an SSH login names the machine behind it, not its ID.
#[test]
fn net_14_a_first_hop_that_needs_a_login_names_the_machine_behind_it() {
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
        said.starts_with(
            "Error: Could not reach provider through middle: Could not connect to middle at middle: "
        ) && !said.contains(&provider_id),
        "{said}\n{}",
        origin.daemon_log()
    );
}
