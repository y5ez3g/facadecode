//! Requests, responses and watches multiplexed over one machine link.

use std::collections::HashMap;
use std::future::{Future, poll_fn};
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Poll, ready};
use std::time::{Duration, SystemTime};

use facade_base::address::{full_machine_id, short_machine_id};
use facade_base::api_v1::daemon::{
    AttachBinding, BatchStopAccepted, Caller, CancelParams, ChangedParams, ForwardParams,
    ForwardRequest, ForwardWatchResult, InternalAttachResize, InternalAttachResizeArgs,
    InternalEnsureRoute, MachineQuery, MachineSleepingParams, MachineState, MessageRef,
    QueryStatus, StartQueuedParams, StopAcceptedParams, UnwatchParams, WatchEndedParams, methods,
};
use facade_base::api_v1::{
    CallParams, EmptyResult, ErrorBody, MAX_LINE_BYTES, MachineMessage, MalformedRequest,
    Notification, Operation, Request, Response, ResponseBody, decode_arguments,
};
use facade_base::model::machine::{
    ExecutionOutcome, MachineIdentity, MachineResponseState, Unreached,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::network::activity::{Activity, BeginSessionWork, SessionActivity, SessionHold};
use crate::network::wire::{
    self, Deadline, Reader, SessionWork, deadline_after, expires, is_uuid_v4,
};
use crate::records::api::Cancel;

type Change = Result<Value, ErrorBody>;
type Answer = Result<Reply, RequestFailure>;
pub(super) type WatchObserver = Box<dyn FnMut(Instant, &Value) + Send>;

/// The transport budget for reading an expired start's existing receipt.
pub(super) const START_RECEIPT_WAIT: Duration = Duration::from_secs(3);

const AGENT_WATCH_GRACE: Duration = Duration::from_millis(500);
/// How long a foreground request in flight can hold the agents watch back, from activation.
const AGENT_WATCH_CAP: Duration = Duration::from_secs(3);

pub(super) const UPGRADE_LOCAL: &str = "Upgrade local Facade Framework and retry.";
const UPGRADE_DIALER: &str = "The machine opening this saved connection runs an older Facade Framework build than its destination. Upgrade the dialing machine and retry.";

#[derive(Debug)]
pub(super) enum RequestFailure {
    Unreachable(ErrorBody),
    TimedOut(ErrorBody),
    Failed(ErrorBody, Option<SystemTime>),
}

impl RequestFailure {
    pub(super) fn from_reply(error: ErrorBody, received_at: SystemTime) -> Self {
        // A relay can report that its route to the target ended.
        if error.data.reason != "unavailable"
            || !error.data.details.as_ref().is_some_and(|details| {
                details.contains_key("execution") && details.contains_key("machine")
            })
        {
            return Self::Failed(error, Some(received_at));
        }
        if wire::reports_timeout(&error) {
            return Self::TimedOut(error);
        }
        Self::Unreachable(error)
    }

    pub(super) fn observation(&self) -> (MachineResponseState, Option<SystemTime>) {
        match self {
            Self::Unreachable(_) => (MachineResponseState::Unreachable, None),
            Self::TimedOut(_) => (MachineResponseState::TimedOut, None),
            Self::Failed(_, at) => (MachineResponseState::Failed, *at),
        }
    }
}

impl From<RequestFailure> for ErrorBody {
    fn from(failure: RequestFailure) -> Self {
        match failure {
            RequestFailure::Unreachable(error)
            | RequestFailure::TimedOut(error)
            | RequestFailure::Failed(error, _) => error,
        }
    }
}

pub(crate) struct TargetRequest {
    pub(crate) forward: ForwardParams,
    pub(crate) arrived: Instant,
    pub(crate) deadline: Deadline,
    pub(crate) cancelled: watch::Receiver<bool>,
    pub(crate) progress: Option<CallProgress>,
    pub(crate) reply: oneshot::Sender<TargetReply>,
}

pub(crate) enum TargetReply {
    Call(Result<Value, ErrorBody>),
    Watch {
        snapshot: Value,
        changes: mpsc::Receiver<Result<Value, ErrorBody>>,
        view: Option<AttachBinding>,
    },
}

pub(crate) struct Forwarded {
    pub(crate) from_name: Option<String>,
    pub(crate) start_result: Option<MessageRef>,
    pub(crate) remaining: Option<Duration>,
    pub(crate) arrived: Instant,
    pub(crate) deadline: Option<Instant>,
}

pub(crate) type StopNotice = Box<dyn FnOnce(BatchStopAccepted) + Send>;
pub(crate) type StartupNotice = Box<dyn FnOnce(u32) + Send>;

pub(crate) enum CallProgress {
    StartupQueued(StartupNotice),
    StopAccepted(StopNotice),
}

impl CallProgress {
    pub(crate) fn startup(self) -> Option<StartupNotice> {
        match self {
            Self::StartupQueued(notice) => Some(notice),
            Self::StopAccepted(_) => None,
        }
    }

    pub(crate) fn stop(self) -> Option<StopNotice> {
        match self {
            Self::StopAccepted(notice) => Some(notice),
            Self::StartupQueued(_) => None,
        }
    }
}

/// A call's cancellation signal, deadline, forwarding details and progress callback.
pub(crate) struct CallContext {
    pub(crate) cancel: Cancel,
    pub(crate) deadline: Option<std::time::Instant>,
    /// Details of a forwarded call, or `None` for a local call.
    pub(crate) incoming: Option<Forwarded>,
    pub(crate) progress: Option<CallProgress>,
}

pub(crate) struct ReceivedChange {
    pub(crate) value: Value,
    pub(super) received_at: SystemTime,
}

type WatchUpdate = Result<ReceivedChange, RequestFailure>;

pub(super) enum RequestRoute<'a> {
    Ordinary(Option<CallProgress>),
    Resize(Option<&'a WatchRoute>),
}

fn change_result(update: WatchUpdate) -> Change {
    update.map(|change| change.value).map_err(Into::into)
}

/// Applies machine frames to the routes of this connection.
pub(super) trait SessionHandler: Clone + Send + Sync + 'static {
    fn replace_table(&self, table: Value) -> Result<(), ErrorBody>;
    fn sleeping(&self);
    fn identity(&self, machine_id: &str) -> MachineIdentity;

    fn receive(
        &self,
        forward: ForwardParams,
        arrived: Instant,
        deadline: Deadline,
        cancelled: watch::Receiver<bool>,
        route: RequestRoute<'_>,
    ) -> impl Future<Output = Result<Delivery, ErrorBody>> + Send;
}

pub(crate) struct Subscription {
    pub(crate) snapshot: Value,
    pub(super) received_at: SystemTime,
    pub(crate) view: Option<AttachBinding>,
    changes: mpsc::UnboundedReceiver<WatchUpdate>,
    _request: Pending,
}

impl Subscription {
    /// The final item is an error if the remote watch or its link ended.
    pub(crate) async fn next(&mut self) -> Option<Result<Value, ErrorBody>> {
        self.next_with_receipt().await.map(change_result)
    }

    pub(super) async fn next_with_receipt(&mut self) -> Option<WatchUpdate> {
        self.changes.recv().await
    }

    pub(crate) fn route(&self) -> WatchRoute {
        self._request.watch_route()
    }
}

/// A request sent along the route already used by a live watch.
#[derive(Clone)]
pub(crate) struct WatchRoute {
    peer: Arc<Peer>,
    request: u64,
    machine: MachineIdentity,
    route: Vec<String>,
}

impl WatchRoute {
    pub(crate) async fn resize(
        &self,
        caller: &Caller,
        args: InternalAttachResizeArgs,
        timeout: Duration,
    ) -> Result<(), ErrorBody> {
        let forward = ForwardParams {
            route: self.route.clone(),
            caller: caller.clone(),
            request: ForwardRequest::Call(CallParams {
                op: InternalAttachResize::NAME.to_owned(),
                args: json!(args),
            }),
            time_left_ms: None,
            from_name: None,
            start_result: None,
        };
        let deadline = deadline_after(Some(timeout));
        let Delivery::Relayed(_, reply) = self.relay_resize(forward, deadline).await? else {
            unreachable!("resize on a remote route");
        };
        match reply {
            Reply::Call { result, .. } => decode_arguments::<EmptyResult>(result?).map(|_| ()),
            Reply::Watch { .. } => Err(ErrorBody::invalid_argument("Expected a resize response.")),
        }
    }

    pub(super) async fn relay_resize(
        &self,
        forward: ForwardParams,
        deadline: Deadline,
    ) -> Result<Delivery, ErrorBody> {
        if forward.route != self.route {
            return Err(view_ended());
        }
        let mut pending = self.peer.start_request(
            forward,
            deadline,
            self.machine.clone(),
            Some(self.request),
            None,
            None,
        )?;
        let response = pending.answer(deadline).await?;
        Ok(Delivery::Relayed(pending, response))
    }
}

fn view_ended() -> ErrorBody {
    wire::error("not_found", "The remote terminal watch ended.")
}

pub(super) enum Reply {
    Call {
        result: Result<Value, ErrorBody>,
        received_at: SystemTime,
    },
    Watch {
        snapshot: Value,
        changes: mpsc::UnboundedReceiver<WatchUpdate>,
        received_at: SystemTime,
        view: Option<AttachBinding>,
    },
}

pub(super) enum Delivery {
    Local(TargetReply),
    Relayed(Pending, Reply),
}

enum Changes {
    Local(mpsc::Receiver<Change>),
    Relayed {
        changes: mpsc::UnboundedReceiver<WatchUpdate>,
        pending: Pending,
    },
}

struct WatchSource {
    caller: Caller,
    route: Vec<String>,
}

struct WatchStream {
    snapshot: Value,
    changes: Changes,
    view: Option<AttachBinding>,
}

impl Changes {
    fn downstream(&self) -> Option<WatchRoute> {
        match self {
            Self::Local(_) => None,
            Self::Relayed { pending, .. } => Some(pending.watch_route()),
        }
    }

    async fn next(&mut self) -> Option<Change> {
        match self {
            Self::Local(changes) => changes.recv().await,
            Self::Relayed { changes, .. } => changes.recv().await.map(change_result),
        }
    }
}

pub(super) struct Pending {
    peer: Arc<Peer>,
    id: u64,
    machine: MachineIdentity,
    route: Vec<String>,
    opens_route: bool,
    reply: oneshot::Receiver<Answer>,
}

impl Pending {
    pub(super) async fn answer(&mut self, deadline: Deadline) -> Answer {
        let mut answer = tokio::select! {
            biased;
            answer = &mut self.reply => answer.unwrap_or_else(|_| {
                Err(RequestFailure::Unreachable(wire::unavailable(
                    self.machine.clone(),
                    ExecutionOutcome::OutcomeUnknown,
                    "The machine session closed.",
                )))
            }),
            () = expires(deadline) => {
                let sent = self.peer.release(self.id);
                // The writer or disconnect can finish this waiter as its deadline fires.
                if sent.is_none() && let Ok(answer) = self.reply.try_recv() {
                    answer
                } else {
                    Err(RequestFailure::TimedOut(wire::unavailable(
                        self.machine.clone(),
                        execution(sent.unwrap_or(true)),
                        wire::REQUEST_TIMEOUT,
                    )))
                }
            },
        };
        if self.opens_route
            && let Ok(Reply::Call {
                result: Err(error), ..
            }) = &mut answer
        {
            project_route_failure(error, &self.machine);
        }
        answer
    }

    fn watch_route(&self) -> WatchRoute {
        WatchRoute {
            peer: self.peer.clone(),
            request: self.id,
            machine: self.machine.clone(),
            route: self.route.clone(),
        }
    }

    pub(super) fn watch(
        self,
        snapshot: Value,
        changes: mpsc::UnboundedReceiver<WatchUpdate>,
        received_at: SystemTime,
        view: Option<AttachBinding>,
    ) -> Subscription {
        Subscription {
            snapshot,
            received_at,
            view,
            changes,
            _request: self,
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = self.peer.release(self.id);
    }
}

fn execution(sent: bool) -> ExecutionOutcome {
    if sent {
        ExecutionOutcome::OutcomeUnknown
    } else {
        ExecutionOutcome::NotExecuted
    }
}

pub(super) fn remaining(deadline: Deadline) -> Option<u64> {
    deadline.map(|until| {
        u64::try_from(until.saturating_duration_since(Instant::now()).as_millis())
            .unwrap_or(u64::MAX)
    })
}

pub(super) struct Peer {
    state: Mutex<State>,
    outbox: mpsc::UnboundedSender<Output>,
    stopped: watch::Sender<bool>,
    agent_watch_at: watch::Sender<Deadline>,
    /// Foreground requests in flight on this session, either way: they hold the agents watch back.
    foreground_in_flight: Arc<watch::Sender<usize>>,
    activity: Arc<Activity>,
    begin_work: Option<Arc<BeginSessionWork>>,
}

/// One foreground request in flight, counted until it is answered, released or abandoned.
struct InFlight(Arc<watch::Sender<usize>>);

impl InFlight {
    fn new(count: &Arc<watch::Sender<usize>>) -> Self {
        count.send_modify(|count| *count += 1);
        Self(count.clone())
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count -= 1);
    }
}

struct State {
    open: bool,
    next: u64,
    outgoing: HashMap<u64, Outgoing>,
    watches: HashMap<u64, u64>,
    incoming: HashMap<u64, Inbound>,
    foreground: Option<SessionActivity>,
    /// The daemon's work for the open session itself, from activation until it closes.
    open_work: Option<SessionHold>,
}

enum Outgoing {
    Waiting {
        machine: MachineIdentity,
        sent: bool,
        wants_watch: bool,
        reply: oneshot::Sender<Answer>,
        activity: Option<SessionActivity>,
        observer: Option<WatchObserver>,
        progress: Option<CallProgress>,
        _in_flight: Option<InFlight>,
    },
    Watching {
        machine: MachineIdentity,
        watch: u64,
        view: Option<AttachBinding>,
        changes: mpsc::UnboundedSender<WatchUpdate>,
        activity: Option<SessionActivity>,
        observer: Option<WatchObserver>,
    },
}

pub(super) enum Output {
    Forward {
        id: u64,
        forward: ForwardParams,
        deadline: Deadline,
    },
    Request(Request),
    Response(Response),
    Notification(Notification, Option<oneshot::Sender<()>>),
}

enum ReadEnd {
    Closed,
    Rejected(MalformedRequest),
}

impl Peer {
    pub(super) fn new(
        begin_work: Option<Arc<BeginSessionWork>>,
    ) -> (Arc<Self>, mpsc::UnboundedReceiver<Output>) {
        let (outbox, output) = mpsc::unbounded_channel();
        let peer = Arc::new(Self {
            state: Mutex::new(State {
                open: true,
                next: wire::FIRST_REQUEST_ID,
                outgoing: HashMap::new(),
                watches: HashMap::new(),
                incoming: HashMap::new(),
                foreground: None,
                open_work: None,
            }),
            outbox,
            stopped: watch::channel(false).0,
            agent_watch_at: watch::channel(None).0,
            foreground_in_flight: Arc::new(watch::channel(0).0),
            activity: Arc::default(),
            begin_work,
        });
        (peer, output)
    }

    pub(super) fn notify(&self, notification: Notification) {
        let _ = self.outbox.send(Output::Notification(notification, None));
    }

    pub(super) fn notify_drained(&self, notification: Notification) -> oneshot::Receiver<()> {
        let (flushed, receipt) = oneshot::channel();
        let _ = self
            .outbox
            .send(Output::Notification(notification, Some(flushed)));
        receipt
    }

    /// Starts the session's idle timer, and counts the open session as the daemon's work until it
    /// closes, so the daemon stays while a reply can still come back over it.
    pub(super) fn open(&self) {
        let work = self
            .begin_work
            .as_ref()
            .and_then(|begin| begin(SessionWork::Open));
        let mut state = self.state.lock().unwrap();
        if state.open {
            state.open_work = work;
        }
        drop(state);
        self.agent_watch_at
            .send_replace(Some(Instant::now() + AGENT_WATCH_GRACE));
        self.activity.start();
    }

    /// NET-55: waits for the first foreground reply or the grace limit before syncing agents. A
    /// foreground request still in flight at the limit keeps waiting for its reply, up to the cap:
    /// the snapshot then goes behind that reply, not ahead of it.
    pub(super) async fn wait_for_agent_watch(&self) {
        let mut start_at = self.agent_watch_at.subscribe();
        let deadline = *start_at.borrow_and_update();
        let Some(deadline) = deadline else { return };
        let cap = deadline - AGENT_WATCH_GRACE + AGENT_WATCH_CAP;
        let mut in_flight = self.foreground_in_flight.subscribe();
        let mut stopped = self.stopped.subscribe();
        tokio::select! {
            _ = start_at.wait_for(Option::is_none) => {}
            () = async {
                tokio::time::sleep_until(deadline).await;
                tokio::select! {
                    _ = in_flight.wait_for(|count| *count == 0) => {}
                    () = tokio::time::sleep_until(cap) => {}
                }
            } => {}
            _ = stopped.wait_for(|stopped| *stopped) => {}
        }
    }

    fn foreground_replied(&self) {
        self.agent_watch_at
            .send_if_modified(|start_at| start_at.take().is_some());
    }

    fn hold(&self, kind: SessionWork) -> Result<SessionActivity, &'static str> {
        let work = match &self.begin_work {
            Some(begin) => Some(begin(kind).ok_or("The machine is shutting down.")?),
            None => None,
        };
        self.activity
            .hold(work)
            .ok_or("The machine session closed.")
    }

    pub(super) fn hold_table_sync(&self) -> Option<SessionActivity> {
        if *self.stopped.borrow() {
            return None;
        }
        self.hold(SessionWork::Call).ok()
    }

    /// Keeps this session from closing for being idle. The open session keeps the daemon awake.
    pub(super) fn hold_open(&self) -> Option<SessionActivity> {
        if *self.stopped.borrow() {
            return None;
        }
        self.activity.hold(None)
    }

    pub(super) fn begin_foreground(&self) -> Result<(), ErrorBody> {
        let activity = self
            .hold(SessionWork::Foreground)
            .map_err(|detail| wire::error("unavailable", detail))?;
        self.state.lock().unwrap().foreground = Some(activity);
        Ok(())
    }

    fn reply(&self, response: Response, foreground: bool) {
        if self.outbox.send(Output::Response(response)).is_ok() && foreground {
            // The reverse agents watch goes behind this reply in the same writer queue.
            self.foreground_replied();
        }
    }

    pub(super) fn request(
        self: &Arc<Self>,
        forward: ForwardParams,
        deadline: Deadline,
        machine: MachineIdentity,
    ) -> Result<Pending, ErrorBody> {
        self.request_with_observer(forward, deadline, machine, None)
    }

    pub(super) fn request_reporting(
        self: &Arc<Self>,
        forward: ForwardParams,
        deadline: Deadline,
        machine: MachineIdentity,
        progress: Option<CallProgress>,
    ) -> Result<Pending, ErrorBody> {
        self.start_request(forward, deadline, machine, None, None, progress)
    }

    pub(super) fn request_with_observer(
        self: &Arc<Self>,
        forward: ForwardParams,
        deadline: Deadline,
        machine: MachineIdentity,
        observer: Option<WatchObserver>,
    ) -> Result<Pending, ErrorBody> {
        self.start_request(forward, deadline, machine, None, observer, None)
    }

    fn start_request(
        self: &Arc<Self>,
        forward: ForwardParams,
        deadline: Deadline,
        machine: MachineIdentity,
        resize_watch: Option<u64>,
        observer: Option<WatchObserver>,
        progress: Option<CallProgress>,
    ) -> Result<Pending, ErrorBody> {
        let unavailable = || {
            wire::unavailable(
                machine.clone(),
                ExecutionOutcome::NotExecuted,
                "The machine session closed.",
            )
        };
        let activity = wire::work(&forward)
            .map(|kind| {
                self.hold(kind).map_err(|detail| {
                    wire::unavailable(machine.clone(), ExecutionOutcome::NotExecuted, detail)
                })
            })
            .transpose()?;
        let mut state = self.state.lock().unwrap();
        if !state.open || *self.stopped.borrow() {
            return Err(unavailable());
        }
        if let Some(watch) = resize_watch {
            let binding = resize_arguments(&forward)?.expect("resize request");
            if !matches!(
                state.outgoing.get(&watch),
                Some(Outgoing::Watching { view: Some(view), .. }) if matches_view(view, &binding)
            ) {
                return Err(view_ended());
            }
        }
        let id = state.next;
        state.next += 1;
        let (reply, receiver) = oneshot::channel();
        let in_flight = activity
            .is_some()
            .then(|| InFlight::new(&self.foreground_in_flight));
        let wants_watch = matches!(&forward.request, ForwardRequest::Watch(_));
        let opens_route = matches!(
            &forward.request,
            ForwardRequest::Call(call) if call.op == InternalEnsureRoute::NAME
        );
        let route = if wants_watch {
            forward.route.clone()
        } else {
            Vec::new()
        };
        // The writer takes the state lock before sending the request's first bytes.
        self.outbox
            .send(Output::Forward {
                id,
                forward,
                deadline,
            })
            .map_err(|_| unavailable())?;
        state.outgoing.insert(
            id,
            Outgoing::Waiting {
                machine: machine.clone(),
                sent: false,
                wants_watch,
                reply,
                activity,
                observer,
                progress,
                _in_flight: in_flight,
            },
        );
        Ok(Pending {
            peer: self.clone(),
            id,
            machine,
            route,
            opens_route,
            reply: receiver,
        })
    }

    fn release(&self, id: u64) -> Option<bool> {
        let mut state = self.state.lock().unwrap();
        match state.outgoing.remove(&id) {
            Some(Outgoing::Waiting { sent, .. }) => {
                if sent {
                    self.notify(Notification::new(methods::CANCEL, CancelParams { id }));
                }
                Some(sent)
            }
            Some(Outgoing::Watching { watch, .. }) => {
                state.watches.remove(&watch);
                self.notify(Notification::new(methods::UNWATCH, UnwatchParams { watch }));
                Some(true)
            }
            None => None,
        }
    }

    /// Completes every waiter and releases inbound work even when callers still hold this peer.
    pub(super) fn stop(&self) {
        self.stopped.send_replace(true);
    }

    pub(super) fn close(&self) {
        let (incoming, outgoing, foreground, open_work) = {
            let mut state = self.state.lock().unwrap();
            if !state.open {
                return;
            }
            state.open = false;
            self.stop();
            state.watches.clear();
            (
                std::mem::take(&mut state.incoming),
                std::mem::take(&mut state.outgoing),
                state.foreground.take(),
                state.open_work.take(),
            )
        };
        drop(foreground);
        drop(open_work);
        for (_, inbound) in incoming {
            inbound.cancel.send_replace(true);
        }
        for (_, outgoing) in outgoing {
            match outgoing {
                Outgoing::Waiting {
                    machine,
                    sent,
                    reply,
                    ..
                } => {
                    let _ = reply.send(Err(RequestFailure::Unreachable(wire::unavailable(
                        machine,
                        execution(sent),
                        "The machine session closed.",
                    ))));
                }
                Outgoing::Watching {
                    machine, changes, ..
                } => {
                    let _ = changes.send(Err(RequestFailure::Unreachable(wire::unavailable(
                        machine,
                        ExecutionOutcome::OutcomeUnknown,
                        "The subscription ended when the machine session closed.",
                    ))));
                }
            }
        }
    }

    fn response(&self, response: Response) -> Result<(), ErrorBody> {
        let received_at = SystemTime::now();
        let result = match response.body {
            ResponseBody::Error(error) => Err(error),
            ResponseBody::Result(value) => Ok(value),
        };
        let Some(id) = response.id else {
            return Err(result.err().unwrap_or_else(|| {
                ErrorBody::invalid_argument("A machine response is missing its ID.")
            }));
        };
        let mut state = self.state.lock().unwrap();
        let Some(Outgoing::Waiting { wants_watch, .. }) = state.outgoing.get(&id) else {
            // A dropped waiter may race with a successful watch response already on the wire.
            if !state.outgoing.contains_key(&id)
                && let Ok(value) = result
                && let Some(watch) = watch_number(&value)
                && !state.watches.contains_key(&watch)
            {
                self.notify(Notification::new(methods::UNWATCH, UnwatchParams { watch }));
            }
            return Ok(());
        };
        // Validate the watch metadata before removing the waiter, so a protocol error on this
        // connection still wakes it through the normal close path.
        let watch = match (&result, wants_watch) {
            (Ok(value), true) => Some(decode_arguments::<ForwardWatchResult>(value.clone())?),
            _ => None,
        };
        if watch
            .as_ref()
            .is_some_and(|result| state.watches.contains_key(&result.watch))
        {
            return Err(ErrorBody::invalid_argument(
                "The peer reused an active watch number.",
            ));
        }
        let Some(Outgoing::Waiting {
            machine,
            reply,
            mut activity,
            observer,
            ..
        }) = state.outgoing.remove(&id)
        else {
            unreachable!();
        };
        let foreground = activity.is_some();
        if let Some(ForwardWatchResult {
            watch,
            snapshot,
            view,
        }) = watch
        {
            if ended_snapshot(&snapshot) {
                let _ = activity.take();
            }
            let view = view.filter(|_| activity.is_some());
            let (changes, receiver) = mpsc::unbounded_channel();
            state.watches.insert(watch, id);
            state.outgoing.insert(
                id,
                Outgoing::Watching {
                    machine,
                    watch,
                    view: view.clone(),
                    changes,
                    activity,
                    observer,
                },
            );
            let _ = reply.send(Ok(Reply::Watch {
                snapshot,
                changes: receiver,
                received_at,
                view,
            }));
        } else {
            let _ = reply.send(Ok(Reply::Call {
                result,
                received_at,
            }));
        }
        if foreground {
            self.foreground_replied();
        }
        Ok(())
    }

    fn changed(&self, ChangedParams { watch, change }: ChangedParams) {
        let received_at = SystemTime::now();
        let arrived_at = Instant::now();
        let mut state = self.state.lock().unwrap();
        let mut ended = None;
        if let Some(id) = state.watches.get(&watch).copied()
            && let Some(Outgoing::Watching {
                changes,
                activity,
                view,
                observer,
                ..
            }) = state.outgoing.get_mut(&id)
        {
            if ended_change(&change) {
                *view = None;
                ended = activity.take();
            }
            if let Some(observe) = observer {
                observe(arrived_at, &change);
            }
            let _ = changes.send(Ok(ReceivedChange {
                value: change,
                received_at,
            }));
        }
        drop(state);
        drop(ended);
    }

    fn notify_start_queued(&self, queued: StartQueuedParams) {
        self.notify_progress(queued.id, methods::START_QUEUED, queued);
    }

    fn notify_progress(&self, call: u64, method: &str, params: impl serde::Serialize) {
        let mut state = self.state.lock().unwrap();
        let id = state.next + u64::from(state.next == call);
        state.next = id + 1;
        // An older hop returns method_not_found to this independent progress request.
        let request = Request::new(Some(id), method, params);
        let _ = self.outbox.send(Output::Request(request));
    }

    fn start_queued(&self, params: Value) -> Result<Value, ErrorBody> {
        let queued: StartQueuedParams = decode_arguments(params)?;
        if queued.limit == 0 {
            return Err(ErrorBody::invalid_argument(
                "A startup limit must be positive.",
            ));
        }
        let notice = match self.state.lock().unwrap().outgoing.get_mut(&queued.id) {
            Some(Outgoing::Waiting {
                sent: true,
                progress,
                ..
            }) if matches!(progress, Some(CallProgress::StartupQueued(_))) => {
                progress.take().and_then(CallProgress::startup)
            }
            _ => None,
        };
        if let Some(notice) = notice {
            notice(queued.limit);
        }
        Ok(json!(EmptyResult {}))
    }

    fn stop_accepted(&self, params: Value) -> Result<Value, ErrorBody> {
        let accepted: StopAcceptedParams = decode_arguments(params)?;
        let notice = match self.state.lock().unwrap().outgoing.get_mut(&accepted.id) {
            Some(Outgoing::Waiting {
                sent: true,
                progress,
                ..
            }) if matches!(progress, Some(CallProgress::StopAccepted(_))) => {
                progress.take().and_then(CallProgress::stop)
            }
            _ => None,
        };
        if let Some(notice) = notice {
            notice(accepted.result);
        }
        Ok(json!(EmptyResult {}))
    }

    fn watch_ended(&self, WatchEndedParams { watch, error }: WatchEndedParams) {
        let received_at = SystemTime::now();
        let mut state = self.state.lock().unwrap();
        if let Some(id) = state.watches.remove(&watch)
            && let Some(Outgoing::Watching { changes, .. }) = state.outgoing.remove(&id)
        {
            let _ = changes.send(Err(RequestFailure::from_reply(error, received_at)));
        }
    }

    fn cancel_incoming(&self, id: u64) {
        if let Some(inbound) = self.state.lock().unwrap().incoming.get_mut(&id) {
            inbound.view = None;
            inbound.cancel.send_replace(true);
        }
    }

    fn begin(self: &Arc<Self>, id: u64) -> Result<Incoming, ErrorBody> {
        use std::collections::hash_map::Entry;

        let arrived = Instant::now();
        let mut state = self.state.lock().unwrap();
        if !state.open {
            return Err(wire::error("unavailable", "The machine session closed."));
        }
        let Entry::Vacant(entry) = state.incoming.entry(id) else {
            return Err(ErrorBody::invalid_argument(
                "The peer reused an active request ID.",
            ));
        };
        let (cancel, cancelled) = watch::channel(false);
        entry.insert(Inbound { cancel, view: None });
        Ok(Incoming {
            id,
            peer: self.clone(),
            cancelled,
            arrived,
        })
    }

    pub(super) async fn run<R, W, H>(
        self: &Arc<Self>,
        handler: H,
        mut read: Reader<R>,
        mut write: W,
        mut output: mpsc::UnboundedReceiver<Output>,
    ) -> Result<(), ErrorBody>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
        H: SessionHandler,
    {
        let mut stopped = self.stopped.subscribe();
        let mut writing_frame = false;
        let ended = tokio::select! {
            result = self.read(&handler, &mut read) => result?,
            result = self.write(&mut write, &mut output, &mut writing_frame) => {
                result?;
                ReadEnd::Closed
            }
            _ = stopped.wait_for(|stopped| *stopped) => ReadEnd::Closed,
            () = self.activity.reap() => ReadEnd::Closed,
        };
        if let ReadEnd::Rejected(MalformedRequest { id, error }) = ended {
            self.close();
            // If dropping the write left a partial line, another line would corrupt the diagnostic.
            if !writing_frame {
                wire::reject(&mut write, id, &error).await;
            }
            return Err(error);
        }
        Ok(())
    }

    async fn read(
        self: &Arc<Self>,
        handler: &impl SessionHandler,
        read: &mut Reader<impl AsyncBufRead + Unpin>,
    ) -> Result<ReadEnd, ErrorBody> {
        loop {
            let frame = match read.next().await {
                Ok(Some(frame)) => frame,
                Ok(None) => return Ok(ReadEnd::Closed),
                Err(rejection) => return Ok(ReadEnd::Rejected(rejection)),
            };
            match frame {
                MachineMessage::Response(response) => self.response(response)?,
                MachineMessage::Request(request) => match (request.method.as_str(), request.id) {
                    (methods::FORWARD, Some(id)) => {
                        let incoming = self.begin(id)?;
                        if let Err(error) = self.accept_forward(handler, incoming, request.params) {
                            self.reply(Response::failed(Some(id), error), false);
                        }
                    }
                    (methods::ADVERTISE, None) => {
                        let _activity = self.hold_table_sync();
                        if let Err(error) = handler.replace_table(request.params) {
                            return Ok(ReadEnd::Rejected(MalformedRequest { id: None, error }));
                        }
                    }
                    (methods::MACHINE_SLEEPING, None) => {
                        let MachineSleepingParams {} = decode_arguments(request.params)?;
                        handler.sleeping();
                        return Ok(ReadEnd::Closed);
                    }
                    (methods::CANCEL, None) => {
                        let CancelParams { id } = decode_arguments(request.params)?;
                        self.cancel_incoming(id);
                    }
                    (methods::UNWATCH, None) => {
                        let UnwatchParams { watch } = decode_arguments(request.params)?;
                        self.cancel_incoming(watch);
                    }
                    (methods::CHANGED, None) => self.changed(decode_arguments(request.params)?),
                    (methods::WATCH_ENDED, None) => {
                        self.watch_ended(decode_arguments(request.params)?);
                    }
                    (methods::START_QUEUED | methods::STOP_ACCEPTED, Some(id)) => {
                        let result = if request.method == methods::START_QUEUED {
                            self.start_queued(request.params)
                        } else {
                            self.stop_accepted(request.params)
                        };
                        let response = match result {
                            Ok(result) => Response::ok(id, result),
                            Err(error) => Response::failed(Some(id), error),
                        };
                        self.reply(response, false);
                    }
                    (_, Some(id)) => self.reply(
                        Response::failed(
                            Some(id),
                            ErrorBody::method_not_found("Unexpected machine request."),
                        ),
                        false,
                    ),
                    (_, None) => {
                        return Err(ErrorBody::invalid_argument(
                            "Unexpected machine notification.",
                        ));
                    }
                },
            }
        }
    }

    fn accept_forward(
        self: &Arc<Self>,
        handler: &impl SessionHandler,
        incoming: Incoming,
        params: Value,
    ) -> Result<(), ErrorBody> {
        let forward: ForwardParams = decode_arguments(params)?;
        let budget = if wire::start_receipt_only(&forward) {
            Some(START_RECEIPT_WAIT)
        } else {
            forward.time_left_ms.map(Duration::from_millis)
        };
        let deadline = budget.and_then(|left| incoming.arrived.checked_add(left));
        let binding = resize_arguments(&forward)?;
        if let Some(binding) = binding {
            let send = self
                .state
                .lock()
                .unwrap()
                .incoming
                .values()
                .find_map(|inbound| {
                    let view = inbound.view.as_ref()?;
                    (matches_view(&view.binding, &binding)
                        && view.source.caller == forward.caller
                        && view.source.route == forward.route)
                        .then(|| view.resize.clone())
                });
            send.ok_or_else(view_ended)?
                .send(Resize {
                    incoming,
                    forward,
                    deadline,
                })
                .map_err(|_| view_ended())?;
        } else {
            tokio::spawn(incoming.serve(handler.clone(), forward, deadline));
        }
        Ok(())
    }

    async fn write(
        &self,
        writer: &mut (impl AsyncWrite + Unpin),
        output: &mut mpsc::UnboundedReceiver<Output>,
        writing_frame: &mut bool,
    ) -> Result<(), ErrorBody> {
        while let Some(output) = output.recv().await {
            *writing_frame = true;
            match output {
                Output::Forward {
                    id,
                    forward,
                    deadline,
                } => {
                    self.write_forward(writer, id, forward, deadline).await?;
                }
                Output::Request(request) => wire::send(writer, &request).await?,
                Output::Response(response) => wire::send(writer, &response).await?,
                Output::Notification(notification, flushed) => {
                    wire::send(writer, &notification).await?;
                    if let Some(flushed) = flushed {
                        let _ = flushed.send(());
                    }
                }
            }
            *writing_frame = false;
        }
        Ok(())
    }

    async fn write_forward(
        &self,
        writer: &mut (impl AsyncWrite + Unpin),
        id: u64,
        forward: ForwardParams,
        deadline: Deadline,
    ) -> Result<(), ErrorBody> {
        let left = remaining(deadline);
        if left == Some(0) {
            self.fail_unwritten(id, write_timeout);
            return Ok(());
        }
        let timed = deadline.filter(|_| !wire::start_receipt_only(&forward));
        let line = wire::forward_line(id, forward, timed.is_some());
        let end_bytes = left
            .filter(|_| timed.is_some())
            .map_or(0, |left| wire::forward_end(left).len());
        if line.len() + end_bytes > MAX_LINE_BYTES {
            self.fail_unwritten(id, |_| {
                RequestFailure::Failed(ErrorBody::line_too_long(), None)
            });
            return Ok(());
        }

        let mut started = false;
        let writing = async {
            let Some(first) = self.write_first(writer, id, &line).await? else {
                return Ok(());
            };
            started = true;
            writer.write_all(&line[first..]).await?;
            if let Some(deadline) = timed {
                writer.flush().await?;
                write_forward_end(writer, deadline).await?;
            }
            writer.flush().await
        };
        let written = tokio::select! {
            biased;
            () = expires(deadline) => None,
            result = writing => Some(result),
        };
        match written {
            Some(result) => result.map_err(wire::io_error),
            None if !started => {
                self.fail_unwritten(id, write_timeout);
                Ok(())
            }
            None => Err(wire::io_error(io::Error::new(
                io::ErrorKind::TimedOut,
                "The request timed out while writing its machine frame",
            ))),
        }
    }

    /// Coordinates the first successful write with cancellation so a wholly unsent request
    /// can still be reported as not executed.
    async fn write_first(
        &self,
        writer: &mut (impl AsyncWrite + Unpin),
        id: u64,
        line: &[u8],
    ) -> io::Result<Option<usize>> {
        poll_fn(|cx| {
            let mut state = self.state.lock().unwrap();
            let Some(Outgoing::Waiting { sent, .. }) = state.outgoing.get_mut(&id) else {
                return Poll::Ready(Ok(None));
            };
            let count = ready!(Pin::new(&mut *writer).poll_write(cx, line))?;
            if count == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            *sent = true;
            Poll::Ready(Ok(Some(count)))
        })
        .await
    }

    fn fail_unwritten(&self, id: u64, error: impl FnOnce(MachineIdentity) -> RequestFailure) {
        let mut state = self.state.lock().unwrap();
        if let Some(Outgoing::Waiting { machine, reply, .. }) = state.outgoing.remove(&id) {
            let _ = reply.send(Err(error(machine)));
        }
    }
}

async fn write_forward_end(
    writer: &mut (impl AsyncWrite + Unpin),
    deadline: Instant,
) -> io::Result<()> {
    // Use fresh time when the writer first takes the suffix, including a wait for write readiness.
    let (end, count) = poll_fn(|cx| -> Poll<io::Result<(String, usize)>> {
        let left = remaining(Some(deadline)).expect("timed write");
        if left == 0 {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        let end = wire::forward_end(left);
        let count = ready!(Pin::new(&mut *writer).poll_write(cx, end.as_bytes()))?;
        if count == 0 {
            return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
        }
        Poll::Ready(Ok((end, count)))
    })
    .await?;
    writer.write_all(&end.as_bytes()[count..]).await
}

fn write_timeout(machine: MachineIdentity) -> RequestFailure {
    RequestFailure::TimedOut(wire::unavailable(
        machine,
        ExecutionOutcome::NotExecuted,
        wire::TIMEOUT_BEFORE_SEND,
    ))
}

fn watch_number(result: &Value) -> Option<u64> {
    result.get("snapshot")?;
    result.get("watch")?.as_u64()
}

fn resize_arguments(
    forward: &ForwardParams,
) -> Result<Option<InternalAttachResizeArgs>, ErrorBody> {
    match &forward.request {
        ForwardRequest::Call(call) if call.op == InternalAttachResize::NAME => {
            decode_arguments(call.args.clone()).map(Some)
        }
        _ => Ok(None),
    }
}

fn matches_view(view: &AttachBinding, args: &InternalAttachResizeArgs) -> bool {
    view.viewer == args.viewer && view.boot_id == args.boot_id
}

fn ended_snapshot(snapshot: &Value) -> bool {
    snapshot.get("process").and_then(Value::as_str) == Some("ended")
        || snapshot.get("exit").is_some_and(|exit| !exit.is_null())
}

fn ended_change(change: &Value) -> bool {
    matches!(
        change.get("kind").and_then(Value::as_str),
        Some("exit" | "removed")
    )
}

struct Inbound {
    cancel: watch::Sender<bool>,
    view: Option<InboundView>,
}

struct InboundView {
    binding: AttachBinding,
    source: WatchSource,
    resize: mpsc::UnboundedSender<Resize>,
}

struct Resize {
    incoming: Incoming,
    forward: ForwardParams,
    deadline: Deadline,
}

impl Resize {
    async fn serve(self, handler: &impl SessionHandler, route: Option<&WatchRoute>) {
        let mut cancelled = self.incoming.cancelled.clone();
        let result = tokio::select! {
            biased;
            _ = cancelled.wait_for(|cancelled| *cancelled) => return,
            result = handler.receive(self.forward, self.incoming.arrived, self.deadline, self.incoming.cancelled.clone(), RequestRoute::Resize(route)) => result,
        };
        let result = match result {
            Err(error) => Err(error),
            Ok(
                Delivery::Local(TargetReply::Call(result))
                | Delivery::Relayed(_, Reply::Call { result, .. }),
            ) => result,
            Ok(_) => Err(ErrorBody::invalid_argument("Expected a resize response.")),
        };
        self.incoming.respond(result, true);
    }
}

struct Incoming {
    id: u64,
    peer: Arc<Peer>,
    cancelled: watch::Receiver<bool>,
    arrived: Instant,
}

impl Incoming {
    async fn serve(
        mut self,
        handler: impl SessionHandler,
        forward: ForwardParams,
        deadline: Deadline,
    ) {
        let work = wire::work(&forward);
        let activity = match work.map(|kind| self.peer.hold(kind)).transpose() {
            Ok(activity) => activity,
            Err(detail) => {
                let machine = handler.identity(forward.route.last().map_or("", String::as_str));
                let error = wire::unavailable(machine, ExecutionOutcome::NotExecuted, detail);
                self.respond(Err(error), work.is_some());
                return;
            }
        };
        let _in_flight = activity
            .is_some()
            .then(|| InFlight::new(&self.peer.foreground_in_flight));
        let source = WatchSource {
            caller: forward.caller.clone(),
            route: forward.route.clone(),
        };
        let mut cancelled = self.cancelled.clone();
        let id = self.id;
        let progress = match &forward.request {
            ForwardRequest::Call(call) if call.op == "agent.stop" => {
                let peer = self.peer.clone();
                Some(CallProgress::StopAccepted(Box::new(move |result| {
                    peer.notify_progress(
                        id,
                        methods::STOP_ACCEPTED,
                        StopAcceptedParams { id, result },
                    );
                })))
            }
            ForwardRequest::Call(call)
                if ["agent.start", "agent.resume"].contains(&call.op.as_str())
                    && matches!(forward.caller, Caller::Terminal { .. } | Caller::Ide { .. }) =>
            {
                let peer = self.peer.clone();
                Some(CallProgress::StartupQueued(Box::new(move |limit| {
                    peer.notify_start_queued(StartQueuedParams { id, limit });
                })))
            }
            _ => None,
        };
        let result = tokio::select! {
            biased;
            _ = cancelled.wait_for(|cancelled| *cancelled) => return,
            result = handler.receive(forward, self.arrived, deadline, self.cancelled.clone(), RequestRoute::Ordinary(progress)) => result,
        };
        let result = match result {
            Err(error) => Err(error),
            Ok(Delivery::Local(TargetReply::Call(result))) => result,
            Ok(Delivery::Local(TargetReply::Watch {
                snapshot,
                changes,
                view,
            })) => {
                return self
                    .watch(
                        &handler,
                        source,
                        WatchStream {
                            snapshot,
                            changes: Changes::Local(changes),
                            view,
                        },
                        activity,
                    )
                    .await;
            }
            Ok(Delivery::Relayed(_, Reply::Call { result, .. })) => result,
            Ok(Delivery::Relayed(
                pending,
                Reply::Watch {
                    snapshot,
                    changes,
                    view,
                    ..
                },
            )) => {
                return self
                    .watch(
                        &handler,
                        source,
                        WatchStream {
                            snapshot,
                            changes: Changes::Relayed { changes, pending },
                            view,
                        },
                        activity,
                    )
                    .await;
            }
        };
        self.respond(result, activity.is_some());
    }

    fn respond(&self, result: Result<Value, ErrorBody>, foreground: bool) {
        let response = match result {
            Ok(value) => Response::ok(self.id, value),
            Err(error) => Response::failed(Some(self.id), error),
        };
        self.peer.reply(response, foreground);
    }

    async fn watch(
        &mut self,
        handler: &impl SessionHandler,
        source: WatchSource,
        mut stream: WatchStream,
        mut activity: Option<SessionActivity>,
    ) {
        let foreground = activity.is_some();
        if ended_snapshot(&stream.snapshot) {
            let _ = activity.take();
            stream.view = None;
        }
        let (send_resize, mut resize) = mpsc::unbounded_channel();
        let downstream = stream.changes.downstream();
        if let Some(binding) = &stream.view {
            let mut state = self.peer.state.lock().unwrap();
            let Some(inbound) = state.incoming.get_mut(&self.id) else {
                return;
            };
            if *inbound.cancel.borrow() {
                return;
            }
            inbound.view = Some(InboundView {
                binding: binding.clone(),
                source,
                resize: send_resize,
            });
        }
        self.peer.reply(
            Response::ok(
                self.id,
                ForwardWatchResult {
                    watch: self.id,
                    snapshot: stream.snapshot,
                    view: stream.view,
                },
            ),
            foreground,
        );
        let mut watch_cancelled = self.cancelled.clone();
        loop {
            tokio::select! {
                biased;
                () = async {
                    let _ = self.cancelled.wait_for(|cancelled| *cancelled).await;
                } => return,
                Some(request) = resize.recv() => {
                    // The watch owns its resize order while the session keeps reading replies.
                    tokio::select! {
                        biased;
                        _ = watch_cancelled.wait_for(|cancelled| *cancelled) => return,
                        () = request.serve(handler, downstream.as_ref()) => {}
                    }
                }
                change = stream.changes.next() => match change {
                    Some(Ok(change)) => {
                        if ended_change(&change) {
                            let _ = activity.take();
                            if let Some(inbound) = self.peer.state.lock().unwrap().incoming.get_mut(&self.id) {
                                inbound.view = None;
                            }
                        }
                        self.peer.notify(Notification::new(
                            methods::CHANGED,
                            ChangedParams { watch: self.id, change },
                        ));
                    }
                    ended => {
                        let error = ended.and_then(Result::err).unwrap_or_else(|| {
                            wire::error("unavailable", "The subscription ended.")
                        });
                        self.peer.notify(Notification::new(
                            methods::WATCH_ENDED,
                            WatchEndedParams { watch: self.id, error },
                        ));
                        return;
                    }
                }
            }
        }
    }
}
impl Drop for Incoming {
    fn drop(&mut self) {
        if let Some(inbound) = self.peer.state.lock().unwrap().incoming.remove(&self.id) {
            inbound.cancel.send_replace(true);
        }
    }
}

/// NET-15, SEC-13. Publish only these reasons, never a line supplied by OpenSSH or a proxy.
#[derive(Clone, Copy)]
pub(super) enum SshCause {
    Timeout,
    Refused,
    NoIdentification,
    HostKey,
    Authentication,
    HostNotFound,
    Configuration,
    Other,
}

impl SshCause {
    const NATIVE_PATTERNS: &[(Self, &[&str])] = &[
        (
            SshCause::HostKey,
            &[
                "host key verification failed",
                "remote host identification has changed",
                "no matching host key is known for",
            ],
        ),
        (
            SshCause::Authentication,
            &[
                "permission denied (",
                "too many authentication failures",
                "no supported authentication methods",
            ],
        ),
        (SshCause::HostNotFound, &["could not resolve hostname "]),
        (SshCause::Refused, &["connection refused"]),
        (
            SshCause::Timeout,
            &["connection timed out", "operation timed out"],
        ),
        (
            SshCause::NoIdentification,
            &["kex_exchange_identification:", "banner exchange:"],
        ),
        (
            SshCause::Configuration,
            &[
                "bad configuration option",
                "can't open user config file",
                "cannot open user config file",
            ],
        ),
    ];

    /// NET-54. A remote command may produce text and exit 255. Only native login evidence
    /// identifies an authentication failure and stops retrying with another reader.
    pub(super) fn classify_native(stderr: &str) -> Option<Self> {
        if stderr.trim().is_empty() {
            return None;
        }
        let lower = stderr.to_ascii_lowercase();
        Some(
            Self::NATIVE_PATTERNS
                .iter()
                .find_map(|(cause, patterns)| {
                    patterns
                        .iter()
                        .any(|pattern| lower.contains(pattern))
                        .then_some(*cause)
                })
                .unwrap_or(Self::Other),
        )
    }

    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Timeout => "The SSH connection timed out.",
            Self::Refused => "The SSH connection was refused.",
            Self::NoIdentification => "The SSH server did not send valid identification.",
            Self::HostKey => "The SSH host key could not be verified.",
            Self::Authentication => "SSH authentication failed.",
            Self::HostNotFound => "The SSH host name could not be resolved.",
            Self::Configuration => "OpenSSH could not read its configuration.",
            Self::Other => "The SSH connection failed.",
        }
    }

    pub(super) fn person_reason(self) -> &'static str {
        match self {
            Self::Timeout => "the connection timed out.",
            Self::Refused => "the connection was refused.",
            Self::NoIdentification => "the SSH server did not send valid identification.",
            Self::HostKey => "the SSH host key could not be verified.",
            Self::Authentication => "SSH authentication failed.",
            Self::HostNotFound => "the SSH host name could not be resolved.",
            Self::Configuration => "OpenSSH could not read its configuration.",
            Self::Other => "SSH login failed.",
        }
    }
}

/// NET-15, SEC-13. An older relay can put raw SSH text in an internal route reply.
/// Decode its cause and keep only the structured route outcome before handing it to a caller.
fn project_route_failure(error: &mut ErrorBody, target: &MachineIdentity) {
    let mut details = error.data.details.take().unwrap_or_default();
    let execution = details
        .remove("execution")
        .and_then(|value| serde_json::from_value::<ExecutionOutcome>(value).ok());
    let unreached = details
        .remove("unreached")
        .and_then(|value| serde_json::from_value::<Unreached>(value).ok());
    let mut sleeping = details
        .remove("machines")
        .and_then(|value| serde_json::from_value::<Vec<MachineQuery>>(value).ok())
        .unwrap_or_default();
    sleeping.retain(|row| row.state == MachineState::Sleeping && is_uuid_v4(&row.machine_id));
    for row in &mut sleeping {
        row.short_id = short_machine_id(&row.machine_id);
        row.selector = full_machine_id(&row.machine_id);
        row.status = QueryStatus::Unavailable;
        row.build = None;
        row.last_seen = row
            .last_seen
            .take()
            .filter(|time| facade_base::time::parse_iso_time(time).is_some());
        row.error = None;
        row.ssh_error = None;
    }
    error.message = match unreached {
        Some(Unreached::NotInstalled) => missing_installation(&target.name),
        Some(Unreached::NoSavedConnection) => {
            "There is no saved connection to this machine.".into()
        }
        _ if !sleeping.is_empty() => "The machine is sleeping.".into(),
        _ => {
            let reported = if error.data.reason == "ssh_interaction_required" {
                details
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(&error.message)
            } else {
                &error.message
            };
            peer_failure_cause(reported).into()
        }
    };
    if !matches!(
        error.data.reason.as_str(),
        "unavailable"
            | "ssh_interaction_required"
            | "not_found"
            | "invalid_argument"
            | "refused"
            | "cancelled"
            | "machine_id_conflict"
            | "machine_id_mismatch"
            | "protocol_incompatible"
    ) {
        error.data.reason = "unavailable".into();
    }
    if let Some(execution) = execution {
        wire::detail(error, "execution", json!(execution));
        wire::detail(error, "machine", json!(target));
    }
    if let Some(unreached) = unreached {
        wire::detail(error, "unreached", json!(unreached));
    }
    if !sleeping.is_empty() {
        wire::detail(error, "machines", json!(sleeping));
    }
}

/// SEC-13. A peer may have sent an older OpenSSH diagnostic or a fixed cause from this build.
fn peer_failure_cause(message: &str) -> &'static str {
    let message = message.trim_end();
    // NET-12. Legacy peers give this fixed instruction after the address and build.
    if message.ends_with(UPGRADE_DIALER)
        || (message.contains(" is newer than local build ") && message.ends_with(UPGRADE_LOCAL))
    {
        return UPGRADE_DIALER;
    }
    SshCause::NATIVE_PATTERNS
        .iter()
        .map(|(cause, _)| *cause)
        .find(|cause| message.ends_with(cause.message()))
        .or_else(|| SshCause::classify_native(message))
        .unwrap_or(SshCause::Other)
        .message()
}

pub(super) fn missing_installation(machine: &str) -> String {
    format!(
        "Facade Framework is not installed on {machine}; nothing was installed. Start an agent \
         there over a direct connection, or use the CLI command 'facade machine add' to install \
         it."
    )
}

#[cfg(test)]
mod tests {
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
        assert!(
            (received.received_at..=queued).contains(&at.expect("an error frame was received"))
        );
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
        assert!(opened.elapsed() >= crate::network::activity::idle_delay());
        assert_eq!(
            work.available_permits(),
            0,
            "the work lasts until the close"
        );
        peer.close();
        assert_eq!(work.available_permits(), 1, "the closed session is no work");
    }

    /// NET-15, SEC-13. Legacy errors supply evidence for the common causes, never output text.
    #[test]
    fn a_route_reply_keeps_only_the_recognized_cause() {
        let target = MachineIdentity {
            machine_id: "35b98e3a-4f80-4d0b-9bb1-88b501b11842".into(),
            name: "lab-peer".into(),
        };
        for (reason, message, detail, safe) in [
            (
                "unavailable",
                "Unrecognized failure reading /test/private-config-7",
                "/test/private-config-7",
                "The SSH connection failed.",
            ),
            (
                "ssh_interaction_required",
                "SSH needs interaction.",
                "Warning: Identity file /test/private-key-7 is not accessible.\n+                 user@lab-peer: Permission denied (publickey).",
                "SSH authentication failed.",
            ),
            (
                "unavailable",
                "Could not reach lab-peer through relay: The SSH connection was refused.",
                "unpublished",
                "The SSH connection was refused.",
            ),
            (
                "unavailable",
                "Facade Framework on /test/private-config-7 is newer than local build 0.0.3. Upgrade local Facade Framework and retry.",
                "unpublished",
                "The machine opening this saved connection runs an older Facade Framework build than its destination. Upgrade the dialing machine and retry.",
            ),
        ] {
            let mut error = wire::error(reason, message);
            wire::detail(&mut error, "message", json!(detail));
            wire::detail(
                &mut error,
                "command",
                json!(["ssh", "-i", "/test/private-key-7"]),
            );
            project_route_failure(&mut error, &target);
            assert_eq!(error, wire::error(reason, safe));
            project_route_failure(&mut error, &target);
            assert_eq!(error, wire::error(reason, safe));
        }

        let mut missing = wire::error("not_found", "A note from /test/private-config-7");
        wire::detail(&mut missing, "unreached", json!(Unreached::NotInstalled));
        project_route_failure(&mut missing, &target);
        project_route_failure(&mut missing, &target);
        assert_eq!(missing.data.reason, "not_found");
        assert_eq!(
            missing.message,
            "Facade Framework is not installed on lab-peer; nothing was installed. Start an \
             agent there over a direct connection, or use the CLI command 'facade machine add' \
             to install it."
        );
    }
}
