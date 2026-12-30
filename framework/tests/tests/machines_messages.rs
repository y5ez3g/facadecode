//! Message and notice delivery between machines, including retries after a connection drops.

use std::io::Write;
use std::process::Stdio;
use std::time::{Duration, Instant};

use facade_scenarios::serde_json::{Value, json};
use facade_scenarios::*;

#[test]
fn msg_45_net_21_a_cross_machine_send_replays_its_original_settlement_after_reconnect() {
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
    let unconfirmed = |address: &str| {
        format!(
            "Could not confirm that the message was saved in {address}'s inbox. Confirm with the \
             recipient before sending it again."
        )
    };
    assert_eq!(
        first["error"]["message"],
        unconfirmed(&worker.address),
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
    // This attempt never left, but the first one may have arrived. The origin restarted, so it knows
    // the peer only by its ID.
    let address = format!("{}@{}", worker.id, &peer_id[..8]);
    assert_eq!(
        offline["error"]["message"],
        unconfirmed(&address),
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
fn dapi_26_a_forwarded_send_uses_its_budget_while_waiting_for_admission() {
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
fn net_47_a_v1_peer_without_notice_support_keeps_the_link() {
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

/// A managed creator receives one reserved receipt when its remote child's first prompt fails.
#[test]
fn arch_15_a_remote_childs_first_prompt_result_reaches_its_creator_once() {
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
    holder.wait_for_agent_end("child");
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

/// MSG-13, NET-21: a reply to a waiting command can arrive although the link breaks before the
/// answer. The agent learns that this is not known, by the address it replied to.
#[test]
fn msg_13_net_21_a_reply_to_a_command_over_a_cut_link_is_unconfirmed() {
    let origin = TestHome::new("reply-cut-origin");
    let peer = TestHome::new("reply-cut-peer");
    name_machine(&origin, "origin");
    let peer_id = name_machine(&peer, "peer");
    let worker = peer.start_named_fake("worker", &[]);
    let link = ObservedMachineLink::bridge(&peer, &origin, None, Some("internal.command_reply"));
    wait_for_route(&origin, &peer_id, &[&peer_id]);
    let mut receiver = McpTestClient::open_configured(&peer, &worker.id);
    let mut shell = origin
        .command(&test_binaries().facade)
        .args(["send", "-r", &worker.address, "Did the build pass?"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut inbox = Value::Null;
    assert!(
        wait_until(LOADED_TIMEOUT, || {
            inbox = receiver.call("read_messages", json!({ "last": 1 }));
            inbox["data"]["messages"][0]["from"].is_string()
        }),
        "the request did not arrive: {inbox}"
    );
    let original = &inbox["data"]["messages"][0];
    let reply = json!({ "to": original["from"], "reply_to": original["id"], "text": "Yes" });
    let answer = std::thread::scope(|scope| {
        let replying = scope.spawn(|| receiver.call("send_message", reply));
        observed_frame(&link.from_front, "the reply to the command", |frame| {
            forwards_call(frame, "internal.command_reply")
        });
        drop(link);
        replying.join().unwrap()
    });
    let _ = shell.kill();
    let _ = shell.wait();
    assert_eq!(answer["status"], "failure", "{answer}");
    assert_eq!(answer["reason"], "unavailable", "{answer}");
    assert_eq!(
        answer["message"], "Could not confirm that the reply reached c1@peer.",
        "{answer}"
    );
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
