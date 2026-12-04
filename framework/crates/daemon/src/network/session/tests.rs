use facade_base::api_v1::Request;
use facade_base::api_v1::daemon::{AdvertiseParams, MachineInfo, MachineState, WatchResult};
use facade_base::model::machine::MachineResponseState;
use serde_json::json;
use tokio::io::{BufReader, duplex, split};
use tokio::sync::Semaphore;

use super::*;

#[derive(Clone)]
struct Handler {
    tables: mpsc::UnboundedSender<AdvertiseParams>,
    forwarded: mpsc::UnboundedSender<Forwarded>,
    work: Arc<Semaphore>,
}

struct Forwarded {
    forward: ForwardParams,
    deadline: Deadline,
    cancelled: watch::Receiver<bool>,
    answer: oneshot::Sender<Result<Delivery, ErrorBody>>,
}

impl SessionHandler for Handler {
    fn replace_table(&self, table: Value) -> Result<(), ErrorBody> {
        assert_eq!(self.work.available_permits(), 0);
        assert!(self.tables.send(decode_arguments(table)?).is_ok());
        Ok(())
    }

    fn sleeping(&self) {
        panic!("unexpected sleep notice");
    }

    fn identity(&self, machine_id: &str) -> MachineIdentity {
        MachineIdentity {
            machine_id: machine_id.into(),
            name: machine_id.into(),
        }
    }

    async fn receive(
        &self,
        forward: ForwardParams,
        _arrived: Instant,
        deadline: Deadline,
        cancelled: watch::Receiver<bool>,
        _route: RequestRoute<'_>,
    ) -> Result<Delivery, ErrorBody> {
        let (answer, result) = oneshot::channel();
        assert!(
            self.forwarded
                .send(Forwarded {
                    forward,
                    deadline,
                    cancelled,
                    answer
                })
                .is_ok()
        );
        result.await.unwrap()
    }
}

async fn watch_snapshot(from_peer: &mut Reader<impl AsyncBufRead + Unpin>, id: u64) -> Value {
    let Some(MachineMessage::Response(response)) = from_peer.next().await.unwrap() else {
        panic!("expected a watch response");
    };
    assert_eq!(response.id, Some(id));
    let ResponseBody::Result(result) = response.body else {
        panic!("expected a successful watch");
    };
    let result: WatchResult = decode_arguments(result).unwrap();
    assert_eq!(result.watch, id);
    result.snapshot
}

/// NET-55: an idle link becomes ready for agents sync within the activation grace.
#[tokio::test(start_paused = true)]
async fn the_agents_watch_starts_after_the_idle_grace() {
    let (peer, _) = Peer::new(None);
    peer.open();
    let activated = Instant::now();
    peer.wait_for_agent_watch().await;
    assert_eq!(activated.elapsed(), Duration::from_millis(500));
}

fn status_call() -> ForwardParams {
    decode_arguments(json!({
        "route": ["peer"],
        "caller": { "kind": "terminal", "machine_id": "origin" },
        "method": methods::CALL, "params": { "op": "daemon.status", "args": {} },
    }))
    .unwrap()
}

fn peer_machine() -> MachineIdentity {
    MachineIdentity {
        machine_id: "peer".into(),
        name: "peer".into(),
    }
}

/// NET-55: a foreground request in flight at the grace limit keeps the agents watch behind its
/// reply.
#[tokio::test(start_paused = true)]
async fn the_agents_watch_waits_past_the_grace_for_a_reply_in_flight() {
    let (peer, _output) = Peer::new(None);
    peer.open();
    let activated = Instant::now();
    let pending = peer.request(status_call(), None, peer_machine()).unwrap();
    let replied = {
        let peer = peer.clone();
        let id = pending.id;
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            peer.response(Response::ok(id, json!({}))).unwrap();
        })
    };
    peer.wait_for_agent_watch().await;
    assert_eq!(activated.elapsed(), Duration::from_millis(1200));
    replied.await.unwrap();
}

/// NET-55: a foreground request abandoned past the grace limit releases the agents watch.
#[tokio::test(start_paused = true)]
async fn the_agents_watch_starts_when_the_request_in_flight_is_abandoned() {
    let (peer, _output) = Peer::new(None);
    peer.open();
    let activated = Instant::now();
    let pending = peer.request(status_call(), None, peer_machine()).unwrap();
    let abandoned = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(900)).await;
        drop(pending);
    });
    peer.wait_for_agent_watch().await;
    assert_eq!(activated.elapsed(), Duration::from_millis(900));
    abandoned.await.unwrap();
}

/// NET-55: a reply that never comes holds the agents watch back no longer than the cap.
#[tokio::test(start_paused = true)]
async fn the_agents_watch_starts_at_the_cap_without_a_reply() {
    let (peer, _output) = Peer::new(None);
    peer.open();
    let activated = Instant::now();
    let _pending = peer.request(status_call(), None, peer_machine()).unwrap();
    peer.wait_for_agent_watch().await;
    assert_eq!(activated.elapsed(), Duration::from_secs(3));
}

#[tokio::test(start_paused = true)]
async fn a_session_hands_its_frames_to_the_handler_and_settles_its_watches() {
    let work = Arc::new(Semaphore::new(1));
    let begin_work: Arc<BeginSessionWork> = {
        let work = work.clone();
        Arc::new(move |kind| {
            assert!(matches!(kind, SessionWork::Call));
            Some(Box::new(work.clone().try_acquire_owned().unwrap()))
        })
    };
    let (peer, output) = Peer::new(Some(begin_work));
    let (peer_stream, client_stream) = duplex(4096);
    let (read, write) = split(peer_stream);
    let (client_read, mut to_peer) = split(client_stream);
    let mut from_peer = Reader::new(BufReader::new(client_read));
    let (tables, mut advertised) = mpsc::unbounded_channel();
    let (forwarded, mut requests) = mpsc::unbounded_channel();
    let session = peer.clone();
    let handler = Handler {
        tables,
        forwarded,
        work: work.clone(),
    };
    let running = tokio::spawn(async move {
        let result = session
            .run(handler, Reader::new(BufReader::new(read)), write, output)
            .await;
        session.close();
        result
    });

    tokio::time::timeout(Duration::from_secs(5), async {
        let table = AdvertiseParams {
            machines: vec![MachineInfo {
                machine_id: "origin".into(),
                short_id: "origin".into(),
                selector: "@origin".into(),
                state: MachineState::Online,
                last_seen: None,
                ssh_error: None,
                name: "Origin".into(),
                boot_id: Some("origin-start".into()),
                build: Some("test-build".into()),
                route: Some(Vec::new()),
                connections: Vec::new(),
            }],
        };
        wire::send(&mut to_peer, &Notification::new(methods::ADVERTISE, &table))
            .await
            .unwrap();
        assert_eq!(json!(advertised.recv().await.unwrap()), json!(table));
        assert_eq!(work.available_permits(), 1);

        let params = json!({
            "route": ["receiver", "destination"], "time_left_ms": 1_000,
            "caller": { "kind": "terminal", "machine_id": "origin" },
            "method": methods::WATCH, "params": { "topic": "agents", "args": {} },
        });
        let id = wire::FIRST_REQUEST_ID;
        let sent = Instant::now();
        wire::send(
            &mut to_peer,
            &Request::new(Some(id), methods::FORWARD, &params),
        )
        .await
        .unwrap();
        let mut received = requests.recv().await.unwrap();
        assert_eq!(json!(received.forward), params);
        assert_eq!(received.deadline, Some(sent + Duration::from_secs(1)));
        assert!(!*received.cancelled.borrow());

        let destination = MachineIdentity {
            machine_id: "destination".into(),
            name: "Destination".into(),
        };
        let (downstream, mut downstream_output) = Peer::new(None);
        let mut pending = downstream
            .request(
                decode_arguments(params.clone()).unwrap(),
                received.deadline,
                destination.clone(),
            )
            .unwrap();
        assert!(matches!(
            downstream_output.recv().await,
            Some(Output::Forward { .. })
        ));
        let downstream_watch = 42;
        let snapshot = json!({ "agents": [] });
        downstream
            .response(Response::ok(
                pending.id,
                WatchResult {
                    watch: downstream_watch,
                    snapshot: snapshot.clone(),
                },
            ))
            .unwrap();
        let reply = pending.answer(received.deadline).await.unwrap();
        assert!(
            received
                .answer
                .send(Ok(Delivery::Relayed(pending, reply)))
                .is_ok()
        );
        assert_eq!(watch_snapshot(&mut from_peer, id).await, snapshot);

        wire::send(
            &mut to_peer,
            &Notification::new(methods::UNWATCH, UnwatchParams { watch: id }),
        )
        .await
        .unwrap();
        assert!(
            *received
                .cancelled
                .wait_for(|cancelled| *cancelled)
                .await
                .unwrap()
        );
        let Some(Output::Notification(unwatch, None)) = downstream_output.recv().await else {
            panic!("expected the downstream watch to be released");
        };
        assert_eq!(unwatch.method, methods::UNWATCH);
        assert_eq!(unwatch.params, json!({ "watch": downstream_watch }));

        let next_id = id + 1;
        wire::send(
            &mut to_peer,
            &Request::new(Some(next_id), methods::FORWARD, &params),
        )
        .await
        .unwrap();
        let (send, changes) = mpsc::channel(1);
        let received = requests.recv().await.unwrap();
        assert!(
            received
                .answer
                .send(Ok(Delivery::Local(TargetReply::Watch {
                    snapshot: snapshot.clone(),
                    changes,
                    view: None,
                })))
                .is_ok()
        );
        assert_eq!(watch_snapshot(&mut from_peer, next_id).await, snapshot);
        let error = wire::error("unavailable", "The provider ended the watch.");
        let expected = json!({ "watch": next_id, "error": &error });
        send.send(Err(error)).await.unwrap();
        let Some(MachineMessage::Request(ended)) = from_peer.next().await.unwrap() else {
            panic!("expected a watch-ended notification");
        };
        assert_eq!(ended.id, None);
        assert_eq!(ended.method, methods::WATCH_ENDED);
        assert_eq!(ended.params, expected);

        let mut waiting = peer
            .request(decode_arguments(params).unwrap(), None, destination)
            .unwrap();
        to_peer.shutdown().await.unwrap();
        running.await.unwrap().unwrap();
        let error = waiting
            .answer(None)
            .await
            .err()
            .expect("the closed session ends the wait");
        assert!(matches!(error, RequestFailure::Unreachable(_)));
        assert_eq!(ErrorBody::from(error).data.reason, "unavailable");
    })
    .await
    .expect("the session exchanges its frames");
}

#[tokio::test(start_paused = true)]
async fn an_error_reply_has_a_receipt_but_a_local_deadline_does_not() {
    let (peer, _output) = Peer::new(None);
    let machine = MachineIdentity {
        machine_id: "peer".into(),
        name: "peer".into(),
    };
    let forward = || {
        decode_arguments(json!({
            "route": ["peer"],
            "caller": { "kind": "terminal", "machine_id": "origin" },
            "method": methods::CALL, "params": { "op": "daemon.status", "args": {} },
        }))
        .unwrap()
    };
    let deadline = Some(Instant::now() + Duration::from_secs(3));
    let mut answered = peer.request(forward(), deadline, machine.clone()).unwrap();
    let mut unanswered = peer.request(forward(), deadline, machine).unwrap();
    let error = wire::error("unavailable", "the peer refused this operation");
    peer.response(Response::failed(Some(answered.id), error.clone()))
        .unwrap();
    let Ok(Reply::Call {
        result: Err(returned),
        received_at,
    }) = answered.answer(deadline).await
    else {
        panic!("a remote error is still a reply");
    };
    assert_eq!(returned, error);
    assert_eq!(
        RequestFailure::from_reply(returned, received_at).observation(),
        (MachineResponseState::Failed, Some(received_at))
    );
    let timeout = unanswered.answer(deadline).await.err().expect("no reply");
    assert!(matches!(timeout, RequestFailure::TimedOut(_)));
    assert_eq!(
        timeout.observation(),
        (MachineResponseState::TimedOut, None)
    );
}

/// START-63: a peer's progress RPC has its own ID. Its refusal or duplicate leaves the original
/// launch to answer in the usual way.
#[tokio::test]
async fn a_peer_start_notice_only_reaches_its_pending_call() {
    let (peer, mut output) = Peer::new(None);
    let (reported, report) = oneshot::channel();
    let mut launch = peer
        .request_reporting(
            decode_arguments(json!({
                "route": ["peer"],
                "caller": { "kind": "terminal", "machine_id": "origin" },
                "method": methods::CALL,
                "params": { "op": "agent.start", "args": {} },
            }))
            .unwrap(),
            None,
            peer_machine(),
            Some(CallProgress::StartupQueued(Box::new(move |limit| {
                reported.send(limit).unwrap()
            }))),
        )
        .unwrap();
    let Some(Output::Forward {
        id,
        forward,
        deadline,
    }) = output.recv().await
    else {
        panic!("the peer must write the launch request");
    };
    assert_eq!(id, launch.id);
    peer.write_forward(&mut tokio::io::sink(), id, forward, deadline)
        .await
        .unwrap();
    peer.start_queued(json!({ "id": id + 100, "limit": 50 }))
        .unwrap();
    peer.start_queued(json!({ "id": id, "limit": 32 })).unwrap();
    peer.start_queued(json!({ "id": id, "limit": 50 })).unwrap();
    assert_eq!(report.await.unwrap(), 32);

    peer.notify_start_queued(facade_base::api_v1::daemon::StartQueuedParams { id, limit: 32 });
    let Some(Output::Request(progress)) = output.recv().await else {
        panic!("the peer must write a separate progress request");
    };
    assert_eq!(progress.method, methods::START_QUEUED);
    assert_ne!(progress.id, Some(id));
    peer.response(Response::failed(
        progress.id,
        ErrorBody::method_not_found("Unexpected machine request."),
    ))
    .unwrap();

    let answer = json!({ "agent": { "name": "launched" } });
    peer.response(Response::ok(id, &answer)).unwrap();
    let Reply::Call { result, .. } = launch.answer(None).await.unwrap() else {
        panic!("the launch must still have its own reply");
    };
    assert_eq!(result.unwrap(), answer);
}

/// DAPI-6, DAPI-21: a peer can report admission only for a sent stop on that connection.
#[tokio::test]
async fn dapi_6_stop_progress_only_reaches_its_outstanding_call() {
    let (peer, mut output) = Peer::new(None);
    let (reported, mut report) = oneshot::channel();
    let mut stop = peer.request_reporting(
        decode_arguments(json!({
            "route": ["peer"],
            "caller": { "kind": "terminal", "machine_id": "origin" },
            "method": methods::CALL,
            "params": { "op": "agent.stop", "args": { "selection": { "kind": "targets", "targets": [] } } },
        })).unwrap(),
        None, peer_machine(),
        Some(CallProgress::StopAccepted(Box::new(move |result| { let _ = reported.send(result); }))),
    ).unwrap();
    let Some(Output::Forward {
        id,
        forward,
        deadline,
    }) = output.recv().await
    else {
        panic!("the peer must write the stop request");
    };
    let accepted = |id| json!({ "id": id, "result": { "items": [] } });
    peer.stop_accepted(accepted(id)).unwrap();
    assert!(report.try_recv().is_err(), "the request is still unsent");
    peer.write_forward(&mut tokio::io::sink(), id, forward, deadline)
        .await
        .unwrap();
    peer.stop_accepted(accepted(id + 100)).unwrap();
    peer.start_queued(json!({"id":id,"limit":32})).unwrap();
    assert!(
        report.try_recv().is_err(),
        "other calls and progress kinds do not settle a stop"
    );
    peer.stop_accepted(accepted(id)).unwrap();
    peer.stop_accepted(accepted(id)).unwrap();
    assert!(report.await.unwrap().items.is_empty());

    let params: StopAcceptedParams = decode_arguments(accepted(id)).unwrap();
    peer.notify_progress(id, methods::STOP_ACCEPTED, params);
    let Some(Output::Request(progress)) = output.recv().await else {
        panic!("a separate progress request must go to the peer");
    };
    assert_eq!(progress.method, methods::STOP_ACCEPTED);
    assert_ne!(progress.id, Some(id));
    peer.response(Response::failed(
        progress.id,
        ErrorBody::method_not_found("Unexpected machine request."),
    ))
    .unwrap();
    let answer = json!({ "items": [] });
    peer.response(Response::ok(id, &answer)).unwrap();
    let Reply::Call { result, .. } = stop.answer(None).await.unwrap() else {
        panic!("the stop keeps its final reply");
    };
    assert_eq!(result.unwrap(), answer);
}

#[test]
fn relayed_deadlines_stay_distinct_from_a_lost_route() {
    let machine = MachineIdentity {
        machine_id: "target".into(),
        name: "target".into(),
    };
    for (detail, state) in [
        (wire::REQUEST_TIMEOUT, MachineResponseState::TimedOut),
        (wire::TIMEOUT_BEFORE_SEND, MachineResponseState::TimedOut),
        (wire::TIMEOUT_BEFORE_TARGET, MachineResponseState::TimedOut),
        (
            "The machine session closed.",
            MachineResponseState::Unreachable,
        ),
    ] {
        let sent = wire::unavailable(machine.clone(), ExecutionOutcome::OutcomeUnknown, detail);
        let received: ErrorBody =
            serde_json::from_value(serde_json::to_value(&sent).unwrap()).unwrap();
        let failure = RequestFailure::from_reply(received, SystemTime::now());
        assert_eq!(failure.observation(), (state, None));
        assert_eq!(ErrorBody::from(failure), sent);
    }
}

#[tokio::test]
async fn watch_receipts_keep_the_frame_time_when_consumption_is_delayed() {
    let (peer, _output) = Peer::new(None);
    let machine = MachineIdentity {
        machine_id: "peer".into(),
        name: "peer".into(),
    };
    let forward = decode_arguments(json!({
        "route": ["peer"],
        "caller": { "kind": "terminal", "machine_id": "origin" },
        "method": methods::WATCH, "params": { "topic": "agents", "args": {} },
    }))
    .unwrap();
    let mut pending = peer.request(forward, None, machine).unwrap();
    let watch = 9;
    peer.response(Response::ok(
        pending.id,
        WatchResult {
            watch,
            snapshot: json!({}),
        },
    ))
    .unwrap();
    let Reply::Watch {
        snapshot,
        changes,
        received_at,
        view,
    } = pending.answer(None).await.unwrap()
    else {
        panic!("the peer answered with a watch");
    };
    let mut subscription = pending.watch(snapshot, changes, received_at, view);

    let before = SystemTime::now();
    let change = json!({ "kind": "updated" });
    peer.changed(ChangedParams {
        watch,
        change: change.clone(),
    });
    let error = wire::error("refused", "the peer ended the watch");
    peer.watch_ended(WatchEndedParams {
        watch,
        error: error.clone(),
    });
    let queued = SystemTime::now();
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert!(SystemTime::now() > queued);

    let received = subscription.next_with_receipt().await.unwrap().unwrap();
    assert_eq!(received.value, change);
    assert!((before..=queued).contains(&received.received_at));
    let failed = subscription
        .next_with_receipt()
        .await
        .unwrap()
        .err()
        .expect("the watch ended");
    let (state, at) = failed.observation();
    assert_eq!(state, MachineResponseState::Failed);
    assert!((received.received_at..=queued).contains(&at.expect("an error frame was received")));
    assert_eq!(ErrorBody::from(failed), error);
    assert!(subscription.next_with_receipt().await.is_none());
}

/// An open session counts as its daemon's work, so the daemon does not exit while a reply can
/// still come back over it. The work ends when the session closes for being idle.
#[tokio::test(start_paused = true)]
async fn an_open_session_is_its_daemons_work_until_its_idle_close() {
    let work = Arc::new(Semaphore::new(1));
    let begin_work: Arc<BeginSessionWork> = {
        let work = work.clone();
        Arc::new(move |kind| {
            assert!(matches!(kind, SessionWork::Open));
            Some(Box::new(work.clone().try_acquire_owned().unwrap()))
        })
    };
    let (peer, output) = Peer::new(Some(begin_work));
    let (peer_stream, _other_end) = duplex(4096);
    let (read, write) = split(peer_stream);
    let handler = Handler {
        tables: mpsc::unbounded_channel().0,
        forwarded: mpsc::unbounded_channel().0,
        work: work.clone(),
    };
    peer.open();
    assert_eq!(work.available_permits(), 0, "the open session is work");
    let opened = Instant::now();

    peer.run(handler, Reader::new(BufReader::new(read)), write, output)
        .await
        .unwrap();
    assert!(opened.elapsed() >= super::super::activity::idle_delay());
    assert_eq!(
        work.available_permits(),
        0,
        "the work lasts until the close"
    );
    peer.close();
    assert_eq!(work.available_permits(), 1, "the closed session is no work");
}
