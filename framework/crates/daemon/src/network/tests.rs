use facade_base::api_v1::daemon::SshTransport;
use facade_base::api_v1::{MachineMessage, Response};
use tokio::io::{BufReader, duplex, split};

use super::*;

fn machine(name: &str, id: u32) -> (Network, mpsc::UnboundedReceiver<Event>) {
    let (events, receiver) = mpsc::unbounded_channel();
    let network = Network::new(
        ConnectedMachine {
            machine_id: format!("{id:08x}-0000-4000-8000-000000000000"),
            boot_id: format!("{id:08x}-0000-4000-8000-000000000001"),
            name: name.into(),
            build: "test".into(),
            ssh_cleans_processes: None,
        },
        None,
        events,
    );
    (network, receiver)
}

fn foreground(destination: &str) -> Origin {
    Origin::Front(FrontConnection {
        transport: MachineTransport::Ssh(SshTransport {
            ssh_destination: destination.into(),
            ssh_args: vec![destination.into()],
            remote_home: None,
        }),
        expected_machine_id: None,
        kind: ConnectionKind::Temporary,
    })
}

fn activate(
    local: &Network,
    remote: &Network,
    origin: Origin,
) -> (Registered, mpsc::UnboundedReceiver<Output>) {
    let greeting = MachineGreeting {
        machine: remote.local_hello(),
        api_version: ApiVersion::MIN,
        foreground: true,
    };
    let (link, output) = local
        .reserve(greeting, origin, advertise::encode(remote.machines()))
        .unwrap();
    link.activate().unwrap();
    (link, output)
}

fn mirror(link: &Registered, remote: &Network) {
    link.network
        .replace_table(
            link.id,
            serde_json::to_value(advertise::encode(remote.machines())).unwrap(),
        )
        .unwrap();
}

fn direct(local: &Network, remote: &Network) -> Option<Arc<Peer>> {
    let remote_id = remote.local_hello().machine_id;
    local.0.state.lock().unwrap().direct(&remote_id).cloned()
}

/// NET-4. Delayed consumers must get the name and saved path from the same publication.
#[tokio::test]
async fn a_route_event_keeps_its_own_names_and_remembered_paths() {
    let (local, mut events) = machine("local", 1);
    let (peer, _) = machine("old-name", 2);
    let (old_hop, _) = machine("old-hop", 3);
    let (new_hop, _) = machine("new-hop", 4);
    let peer_id = peer.local_hello().machine_id;
    let old_path = vec![old_hop.local_hello().machine_id, peer_id.clone()];
    let new_path = vec![new_hop.local_hello().machine_id, peer_id.clone()];
    local.remember_route(peer_id.clone(), old_path.clone());
    let (link, _output) = activate(&local, &peer, Origin::Incoming);

    local.remember_route(peer_id.clone(), new_path.clone());
    peer.rename_local("new-name".into());
    mirror(&link, &peer);

    let versions: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| {
            let Event::RoutesChanged {
                machines,
                remembered_routes,
                ..
            } = event
            else {
                return None;
            };
            let peer = machines.into_iter().find(|row| row.machine_id == peer_id)?;
            Some((peer.name, remembered_routes[&peer_id].clone()))
        })
        .collect();
    assert_eq!(
        versions,
        [("old-name".into(), old_path), ("new-name".into(), new_path)]
    );
}

/// NET-4. Only a complete table from the edge's owner can retire a remembered path.
#[tokio::test]
async fn a_partial_machine_table_cannot_retire_remembered_paths() {
    let (local, mut events) = machine("local", 1);
    let (middle, _) = machine("middle", 2);
    let (previous, _) = machine("previous", 3);
    let (behind, _) = machine("behind", 4);
    let (unseen, _) = machine("unseen", 5);
    let middle_id = middle.local_hello().machine_id;
    let previous_id = previous.local_hello().machine_id;
    let behind_id = behind.local_hello().machine_id;
    let unseen_id = unseen.local_hello().machine_id;
    let paths = BTreeMap::from([
        (
            previous_id.clone(),
            vec![middle_id.clone(), previous_id.clone()],
        ),
        (
            behind_id.clone(),
            vec![middle_id.clone(), previous_id.clone(), behind_id.clone()],
        ),
        (
            unseen_id.clone(),
            vec![middle_id.clone(), unseen_id.clone()],
        ),
    ]);
    for (id, path) in &paths {
        local.remember_route(id.clone(), path.clone());
    }
    // Before the first hop is authenticated, nothing can disprove even the unseen edge.
    local.rename_local("renamed".into());
    assert_eq!(local.0.state.lock().unwrap().remembered_routes, paths);

    for (id, name) in [(&previous_id, "previous"), (&unseen_id, "unseen")] {
        middle.restore_saved_ssh(
            SavedSsh {
                config: crate::SavedConnection {
                    machine_id: id.clone(),
                    ssh_destination: name.into(),
                    remote_home: None,
                },
                argv: vec![name.into()],
                reader: None,
            },
            Some(name.into()),
        );
    }
    let (link, _output) = activate(&local, &middle, Origin::Incoming);
    let (other_link, _other_output) = activate(&local, &middle, foreground("middle"));
    assert_eq!(local.0.state.lock().unwrap().remembered_routes, paths);
    assert!(middle.remove_saved(&previous_id));

    let full = serde_json::to_value(advertise::encode(middle.machines())).unwrap();
    let mut missing_field = full.clone();
    let owner = missing_field["machines"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["machine_id"] == middle_id)
        .unwrap();
    owner.as_object_mut().unwrap().remove("connections");
    let mut missing_owner = full.clone();
    missing_owner["machines"]
        .as_array_mut()
        .unwrap()
        .retain(|row| row["machine_id"] != middle_id);
    for partial in [missing_field, missing_owner] {
        assert!(local.replace_table(link.id, partial).is_err());
        assert_eq!(local.0.state.lock().unwrap().remembered_routes, paths);
    }

    local.replace_table(link.id, full.clone()).unwrap();
    assert_eq!(local.0.state.lock().unwrap().remembered_routes, paths);
    local.replace_table(other_link.id, full).unwrap();
    let remaining = BTreeMap::from([(unseen_id.clone(), paths[&unseen_id].clone())]);
    assert_eq!(local.0.state.lock().unwrap().remembered_routes, remaining);
    let retired: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::RoutesChanged { retired_routes, .. } => Some(retired_routes),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(retired, [previous_id, behind_id]);
}

/// NET-55: the cold send's reply crosses the link before the initial agents watch is sent.
#[tokio::test(start_paused = true)]
async fn the_first_send_answers_before_the_agents_watch() {
    let (local, _) = machine("local", 1);
    let (remote, _) = machine("remote", 2);
    let target = remote.local_hello().machine_id;
    let (link, output) = activate(&local, &remote, Origin::Incoming);
    let (session, tester) = duplex(4096);
    let (read, write) = split(session);
    let (tester_read, mut tester_write) = split(tester);
    let mut frames = Reader::new(BufReader::new(tester_read));
    let running = tokio::spawn(async move {
        link.run(Reader::new(BufReader::new(read)), write, output)
            .await
            .unwrap();
    });

    let watch = ForwardParams {
        route: Vec::new(),
        caller: Caller::Terminal {
            machine_id: local.local_hello().machine_id,
        },
        request: ForwardRequest::Watch(daemon::WatchParams {
            topic: daemon::AgentsTopic::NAME.into(),
            args: serde_json::json!({}),
        }),
        time_left_ms: None,
        from_name: None,
        start_result: None,
    };
    let call = ForwardParams {
        request: ForwardRequest::Call(facade_base::api_v1::CallParams {
            op: "agent.send".into(),
            args: serde_json::json!({
                "to": { "machine_id": target, "agent_id": "a1" },
                "text": "hello",
                "wait_for": "delivery",
            }),
        }),
        ..watch.clone()
    };
    let agents = {
        let local = local.clone();
        let target = target.clone();
        tokio::spawn(async move { local.watch_with_receipt(&target, watch, None).await })
    };
    tokio::task::yield_now().await;
    let send = tokio::spawn(async move { local.call_with_receipt(&target, call, None).await });

    tokio::time::timeout(Duration::from_secs(5), async {
        let MachineMessage::Request(table) = frames.next().await.unwrap().unwrap() else {
            panic!("expected the initial topology announcement");
        };
        assert_eq!(table.method, methods::ADVERTISE);
        let MachineMessage::Request(request) = frames.next().await.unwrap().unwrap() else {
            panic!("expected the foreground send");
        };
        assert_eq!(request.method, methods::FORWARD);
        assert_eq!(request.params["params"]["op"], "agent.send");
        assert!(
            tokio::time::timeout(Duration::from_millis(100), frames.next())
                .await
                .is_err(),
            "the agents watch must wait while the send is delivering"
        );
        wire::send(
            &mut tester_write,
            &Response::ok(request.id.unwrap(), EmptyResult {}),
        )
        .await
        .unwrap();
        send.await.unwrap().unwrap();

        let reply = tokio::time::timeout(Duration::from_millis(100), frames.next())
            .await
            .expect("the watch must start before the grace limit after a reply");
        let MachineMessage::Request(request) = reply.unwrap().unwrap() else {
            panic!("expected the agents watch after the send reply");
        };
        assert_eq!(request.method, methods::FORWARD);
        assert_eq!(request.params["params"]["topic"], "agents");
        let id = request.id.unwrap();
        wire::send(
            &mut tester_write,
            &Response::ok(
                id,
                daemon::ForwardWatchResult {
                    watch: id,
                    snapshot: serde_json::json!({ "agents": [], "machines": [] }),
                    view: None,
                },
            ),
        )
        .await
        .unwrap();
        drop(agents.await.unwrap().unwrap());
        let MachineMessage::Request(unwatch) = frames.next().await.unwrap().unwrap() else {
            panic!("expected the agents watch to close");
        };
        assert_eq!(unwatch.method, methods::UNWATCH);
    })
    .await
    .unwrap();
    drop((frames, tester_write));
    running.await.unwrap();
}

#[tokio::test]
async fn reconnect_does_not_route_to_a_disconnected_stream() {
    for standby_destination in [None, Some("standby")] {
        let (local, _) = machine("local", 1);
        let (remote, _) = machine("remote", 2);
        let (original, _stalled_stream) = activate(&local, &remote, foreground("primary"));
        let (incoming, _) = activate(&remote, &local, Origin::Incoming);
        mirror(&original, &remote);

        let standby = standby_destination.map(|destination| {
            let (link, output) = activate(&local, &remote, foreground(destination));
            let (incoming, _) = activate(&remote, &local, Origin::Incoming);
            (link, output, incoming)
        });

        // Shut only the peer's end, as when the local SSH process still holds its old pipe open.
        drop(incoming);
        if let Some((link, _, _)) = &standby {
            mirror(link, &remote);
        }
        let (replacement, _stream) = activate(&local, &remote, foreground("primary"));
        let current = direct(&local, &remote).unwrap();
        assert!(
            !Arc::ptr_eq(&current, &original.peer),
            "the route should leave the disconnected stream with standby {standby_destination:?}"
        );
        drop(replacement);
        if let Some((link, _, _)) = &standby {
            let fallback = direct(&local, &remote).unwrap();
            assert!(Arc::ptr_eq(&fallback, &link.peer));
        }
        drop(standby);
        assert!(direct(&local, &remote).is_none());
    }
}

#[tokio::test]
async fn a_new_incoming_session_routes_ahead_of_an_earlier_silent_one() {
    let (local, _) = machine("local", 1);
    let (remote, _) = machine("remote", 2);
    // The earlier session stops answering without closing, as after a network cut that also
    // dropped the peer's goodbye.
    let (earlier, _silent_stream) = activate(&local, &remote, Origin::Incoming);
    assert!(Arc::ptr_eq(
        &direct(&local, &remote).unwrap(),
        &earlier.peer
    ));

    let (replacement, _stream) = activate(&local, &remote, Origin::Incoming);
    let current = direct(&local, &remote).unwrap();
    assert!(
        Arc::ptr_eq(&current, &replacement.peer),
        "the route should use the session that just opened"
    );
    drop(replacement);
    assert!(
        direct(&local, &remote).is_none(),
        "the silent session stays out of the routes until it answers"
    );
}

#[tokio::test]
async fn a_parallel_foreground_link_remains_a_fallback_after_its_reply() {
    let (local, mut events) = machine("local", 1);
    let (remote, _) = machine("remote", 2);
    let (original, output) = activate(&local, &remote, foreground("primary"));
    let (_incoming, _) = activate(&remote, &local, Origin::Incoming);
    mirror(&original, &remote);
    let first_peer = original.peer.clone();
    let (session, tester) = duplex(4096);
    let (read, write) = split(session);
    let (tester_read, mut tester_write) = split(tester);
    let session = tokio::spawn(async move {
        original
            .run(Reader::new(BufReader::new(read)), write, output)
            .await
            .unwrap();
    });

    let (parallel, _stream) = activate(&local, &remote, foreground("primary"));
    let selected = direct(&local, &remote).unwrap();
    assert!(Arc::ptr_eq(&selected, &parallel.peer));

    tokio::time::timeout(Duration::from_secs(5), async {
        let mut frames = Reader::new(BufReader::new(tester_read));
        let id = loop {
            let frame = frames.next().await.unwrap().unwrap();
            if let MachineMessage::Request(request) = frame
                && request.method == methods::FORWARD
                && let Some(id) = request.id
            {
                assert_eq!(request.params["params"]["op"], "internal.ensure_route");
                assert_eq!(request.params["params"]["args"]["wake"], false);
                break id;
            }
        };
        wire::send(&mut tester_write, &Response::ok(id, EmptyResult {}))
            .await
            .unwrap();
        drop(parallel);
        loop {
            let fallback = direct(&local, &remote);
            if fallback
                .as_ref()
                .is_some_and(|peer| Arc::ptr_eq(peer, &first_peer))
            {
                break;
            }
            events.recv().await.unwrap();
        }
    })
    .await
    .unwrap();
    drop(tester_write);
    session.await.unwrap();
}
