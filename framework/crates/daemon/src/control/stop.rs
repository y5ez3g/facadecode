//! LIFE-10 to LIFE-12: the daemon that holds a run owns its accepted stop.
//!
//! DAPI-21: settle admission across machines before reporting the complete batch.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use facade_base::api_v1::{self, daemon as wire, daemon::Caller};
use facade_base::model::agent::{AgentKind, AgentLabel, AgentRef, ManagedAgent, Stopper};
use facade_base::model::error::{ErrorBody, Reason};
use facade_kernel::runtime::StopBy;
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use crate::Daemon;
use crate::access::calls::{CallProgress, StopNotice, agent_label_of, sender_from};
use crate::control::startup_slots::StartupSlots;
use crate::network::directory::{QueriedAgents, require_person};
use crate::network::lookup::OperationTarget;
use crate::records::agents::{AgentHandle, StopAnswer, StopTicket, StoppedRun};
use crate::records::api;
use crate::records::api::Cancel;
use crate::records::lifecycle::{Work, WorkGuard};
use crate::records::log;

/// LIFE-15: who asks for a stop, as the run's state keeps it.
fn stopper(caller: &Caller) -> Stopper {
    match caller {
        Caller::Agent { agent, .. } => {
            Stopper::agent(&crate::records::api::agent_ref(agent.clone()))
        }
        Caller::Terminal { .. } => Stopper::CommandLine,
        Caller::Ide { .. } => Stopper::VsCode,
    }
}

struct StopJob {
    agent: AgentHandle,
    caller: Option<Caller>,
    ticket: Arc<StopTicket>,
    _work: WorkGuard,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<StopJob>,
    dispatching: bool,
}

pub(crate) struct StopQueue {
    queue: Mutex<Queue>,
    slots: Arc<StartupSlots>,
}

impl StopQueue {
    pub(crate) fn new() -> Self {
        Self {
            queue: Mutex::default(),
            slots: StartupSlots::for_stops(),
        }
    }

    fn push(&self, job: StopJob) -> bool {
        let mut queue = self.queue.lock().unwrap();
        queue.jobs.push_back(job);
        !std::mem::replace(&mut queue.dispatching, true)
    }

    fn next(&self) -> Option<StopJob> {
        let mut queue = self.queue.lock().unwrap();
        if let Some(job) = queue.jobs.pop_front() {
            return Some(job);
        }
        queue.dispatching = false;
        None
    }
}

impl Daemon {
    /// DAPI-21: Admission is synchronous. Once it succeeds, the caller only owns its wait.
    pub(crate) fn accept_stop(
        self: &Arc<Self>,
        agent: &AgentHandle,
        caller: Option<&Caller>,
        cancel: &Cancel,
        deadline: Option<Instant>,
    ) -> Result<(Arc<StopTicket>, ManagedAgent), ErrorBody> {
        facade_base::test_points::gate_for_test("before-stop-run");
        api::effect_time_left(deadline)?;
        if cancel.is_requested() {
            return Err(ErrorBody::new(
                Reason::Cancelled,
                "The stop was cancelled before execution",
            ));
        }
        if agent.is_unavailable() {
            return Err(ErrorBody::agent_unavailable(agent.id()));
        }
        let work = self.lifecycle.begin(Work::Stop).ok_or_else(|| {
            ErrorBody::new(Reason::Unavailable, "Facade Framework is shutting down")
        })?;
        let Some((ticket, accepted, new)) = agent.accept_stop(caller.map(stopper), &self.changes)
        else {
            let address = self.agent_address(&agent.info().reference())?;
            return Err(ErrorBody::new(
                Reason::Ended,
                format!("{address} has already stopped"),
            ));
        };
        if !new {
            if let Some(Err(error)) = ticket.answer() {
                return Err(error);
            }
            return Ok((ticket, accepted));
        }
        let job = StopJob {
            agent: agent.clone(),
            caller: caller.cloned(),
            ticket: ticket.clone(),
            _work: work,
        };
        if self.stops.push(job) {
            tokio::spawn(self.clone().dispatch_stops());
        }
        Ok((ticket, accepted))
    }

    async fn dispatch_stops(self: Arc<Self>) {
        // LIFE-12: A single dispatcher admits work in queue order. Each task owns its permit.
        while let Some(job) = self.stops.next() {
            if let Some(ended) = self.queued_exit(&job) {
                job.agent.finish_stop(&job.ticket, &self.changes);
                job.ticket.settle(Ok(ended));
                continue;
            }
            let slot = self.stops.slots.acquire_stop().await;
            let daemon = self.clone();
            tokio::spawn(async move {
                let _slot = slot;
                let result = daemon.execute_stop(&job).await;
                if let Err(error) = &result {
                    log(
                        "warn",
                        &format!("stop for #{} failed: {}", job.agent.id(), error.message),
                    );
                }
                job.ticket.settle(result);
                job.agent.finish_stop(&job.ticket, &daemon.changes);
            });
        }
    }

    async fn execute_stop(self: &Arc<Self>, job: &StopJob) -> StopAnswer {
        let _changing = job.agent.lock_run_change().await;
        if let Some(ended) = self.queued_exit(job) {
            return Ok(ended);
        }
        if job.agent.run() != Some(job.ticket.run) {
            return Err(ErrorBody::agent_unavailable(job.agent.id()));
        }
        let creator = job.agent.info().creator_ref();
        let by = match job.ticket.stopper.clone() {
            Some(stopper) if creator.is_some() && stopper.agent_ref() == creator => {
                StopBy::Creator(stopper)
            }
            Some(stopper) => StopBy::Other(stopper),
            None => StopBy::Unknown,
        };
        let stopped = (job.agent.runs()?)
            .stop(job.ticket.run, by)
            .await
            .map_err(|error| self.with_agent_error(&job.agent, error))?;
        if !stopped.already_ended
            && let Some(caller) = &job.caller
        {
            log(
                "info",
                &format!(
                    "#{} stopped #{}",
                    crate::access::calls::sender_from(caller, None).from,
                    job.agent.id()
                ),
            );
        }
        Ok(StoppedRun {
            exit: stopped.exit,
            label: self.agent_label(&job.agent),
        })
    }

    fn queued_exit(&self, job: &StopJob) -> Option<StoppedRun> {
        let record = job.agent.ended_before(&job.ticket)?;
        let exit = record.exit.clone().expect("the queued run ended");
        let label = self
            .agent_address(&record.reference())
            .map(|address| agent_label_of(record, address, job.agent.rule().is_some()));
        Some(StoppedRun { exit, label })
    }
}

struct StopTarget {
    index: usize,
    target: wire::AgentTarget,
    reference: AgentRef,
    agent: Option<AgentLabel>,
}

impl StopTarget {
    fn failed(&self, error: ErrorBody) -> wire::StopItem {
        let label = error_label(&error)
            .filter(|agent| agent.reference == self.reference)
            .or(self.agent.as_ref())
            .cloned()
            .map(api::wire_label);
        failed_item(self.target.clone(), label, error)
    }
}

struct StopPlan {
    items: Vec<Option<wire::StopItem>>,
    groups: BTreeMap<String, Vec<StopTarget>>,
    machines: Option<Vec<wire::MachineQuery>>,
}

impl StopPlan {
    fn new() -> Self {
        Self {
            items: Vec::new(),
            groups: BTreeMap::new(),
            machines: None,
        }
    }

    fn push(&mut self, target: wire::AgentTarget, reference: AgentRef, agent: Option<AgentLabel>) {
        let index = self.items.len();
        self.items.push(None);
        self.groups
            .entry(reference.machine_id.clone())
            .or_default()
            .push(StopTarget {
                index,
                target,
                reference,
                agent,
            });
    }
}

#[derive(Clone)]
struct StopRequest {
    caller: wire::Caller,
    explicit: bool,
    cancel: Cancel,
    deadline: Option<Instant>,
}

impl Daemon {
    pub(crate) async fn stop_selection(
        self: &Arc<Self>,
        caller: &wire::Caller,
        selection: wire::StopSelection,
        mut cancel: Cancel,
        deadline: Option<Instant>,
        forwarded: bool,
        notice: Option<StopNotice>,
    ) -> Result<wire::BatchStopResult, ErrorBody> {
        if forwarded
            && !matches!(&selection, wire::StopSelection::Targets { targets }
            if targets.iter().all(|target| matches!(target, wire::AgentTarget::Reference(reference)
                if reference.machine_id == self.machine_id)))
        {
            return Err(ErrorBody::invalid_argument(
                "A forwarded stop needs exact references on this machine",
            ));
        }
        let request = StopRequest {
            caller: caller.clone(),
            explicit: matches!(selection, wire::StopSelection::Targets { .. }),
            cancel: cancel.clone(),
            deadline,
        };
        let waiting = self.run_stop_batch(request, selection, notice);
        tokio::select! {
            biased;
            () = cancel.requested() => Err(ErrorBody::new(Reason::Cancelled, "The client cancelled this call")),
            result = waiting => result,
        }
    }

    async fn run_stop_batch(
        self: &Arc<Self>,
        request: StopRequest,
        selection: wire::StopSelection,
        notice: Option<StopNotice>,
    ) -> Result<wire::BatchStopResult, ErrorBody> {
        let StopPlan {
            mut items,
            groups,
            machines,
        } = self.plan_stop(&request.caller, selection).await?;
        let mut accepted: Vec<_> = items
            .iter()
            .map(|item| item.clone().map(Into::into))
            .collect();
        let mut jobs = JoinSet::new();
        let mut admissions = Vec::new();
        for (machine, targets) in groups {
            let (send, receive) = oneshot::channel();
            admissions.push(receive);
            let daemon = self.clone();
            let request = request.clone();
            jobs.spawn(async move {
                let result = if machine == daemon.machine_id {
                    daemon.stop_local_group(&targets, &request, send).await
                } else {
                    daemon
                        .stop_remote_group(&machine, &targets, &request, send)
                        .await
                };
                targets
                    .into_iter()
                    .map(|target| target.index)
                    .zip(result)
                    .collect::<Vec<_>>()
            });
        }
        for admission in admissions {
            for (index, item) in admission.await.map_err(ErrorBody::internal)? {
                accepted[index] = Some(item);
            }
        }
        if let Some(notice) = notice {
            notice(wire::BatchStopAccepted {
                items: accepted
                    .into_iter()
                    .map(|item| item.expect("settled admission"))
                    .collect(),
                machines: machines.clone(),
            });
        }
        while let Some(job) = jobs.join_next().await {
            for (index, item) in job.map_err(ErrorBody::internal)? {
                items[index] = Some(item);
            }
        }
        Ok(wire::BatchStopResult {
            items: items
                .into_iter()
                .map(|item| item.expect("settled stop"))
                .collect(),
            machines,
        })
    }

    async fn plan_stop(
        self: &Arc<Self>,
        caller: &wire::Caller,
        selection: wire::StopSelection,
    ) -> Result<StopPlan, ErrorBody> {
        let mut plan = StopPlan::new();
        match selection {
            wire::StopSelection::Targets { targets } => {
                if targets.is_empty() {
                    return Err(ErrorBody::invalid_argument(
                        "Specify at least one agent to stop",
                    ));
                }
                let mut seen = BTreeSet::new();
                for target in targets {
                    match self
                        .addressed_agent(caller, target.clone(), OperationTarget::Stop)
                        .await
                    {
                        Ok(reference) if seen.insert(reference.clone()) => {
                            plan.push(target, reference, None)
                        }
                        Ok(_) => {}
                        Err(error) => {
                            let label = error_label(&error);
                            if label.is_none_or(|agent| seen.insert(agent.reference.clone())) {
                                let label = label.map(|agent| api::wire_label(agent.clone()));
                                plan.items.push(Some(failed_item(target, label, error)));
                            }
                        }
                    }
                }
            }
            wire::StopSelection::All { scope } => {
                require_person(caller)?;
                let QueriedAgents {
                    mut agents,
                    machines,
                    ..
                } = self.query_scoped_agents(caller, scope, false, None).await?;
                agents.sort_by(|a, b| {
                    b.info
                        .started_at
                        .cmp(&a.info.started_at)
                        .then_with(|| a.info.reference.cmp(&b.info.reference))
                });
                for candidate in agents {
                    let label = candidate.label();
                    let target = wire::AgentTarget::Reference(api::wire_ref(&label.reference));
                    if candidate.info.kind == AgentKind::Guest {
                        plan.items.push(Some(wire::StopItem {
                            target,
                            agent: Some(api::wire_label(label)),
                            outcome: wire::StopOutcome::Skipped,
                        }));
                    } else {
                        plan.push(target, label.reference.clone(), Some(label));
                    }
                }
                plan.machines = (!machines.is_empty())
                    .then(|| machines.into_iter().map(api::machine_query).collect());
            }
        }
        Ok(plan)
    }

    async fn stop_local_group(
        self: &Arc<Self>,
        targets: &[StopTarget],
        request: &StopRequest,
        admitted: oneshot::Sender<Vec<(usize, wire::StopAcceptedItem)>>,
    ) -> Vec<wire::StopItem> {
        let waits: Vec<_> = targets
            .iter()
            .map(|target| {
                let agent =
                    self.local_target(&request.caller, &target.reference, OperationTarget::Stop)?;
                let address = self.agent_address(&target.reference)?;
                let (ticket, accepted) = self
                    .accept_stop(
                        &agent,
                        Some(&request.caller),
                        &request.cancel,
                        request.deadline,
                    )
                    .map_err(|error| self.with_agent_error(&agent, error))?;
                let label = agent_label_of(accepted, address, agent.rule().is_some());
                Ok::<_, ErrorBody>((label, ticket))
            })
            .collect();
        let acceptance = targets
            .iter()
            .zip(&waits)
            .map(|(target, wait)| {
                let item = match wait {
                    Ok((label, _)) => wire::StopAcceptedItem {
                        target: target.target.clone(),
                        agent: Some(api::wire_label(label.clone())),
                        outcome: wire::StopAcceptance::Accepted,
                    },
                    Err(error) => target.failed(error.clone()).into(),
                };
                (target.index, item)
            })
            .collect();
        let _ = admitted.send(acceptance);

        let mut items = Vec::with_capacity(targets.len());
        for (target, wait) in targets.iter().zip(waits) {
            let stopped = match wait {
                Ok((_, ticket)) => ticket
                    .wait()
                    .await
                    .and_then(|ended| ended.label.map(|label| (label, ended.exit))),
                Err(error) => Err(error),
            };
            let item = match stopped {
                Ok((label, exit)) => wire::StopItem {
                    target: target.target.clone(),
                    agent: Some(api::wire_label(label)),
                    outcome: wire::StopOutcome::Stopped { exit },
                },
                Err(error) => target.failed(error),
            };
            items.push(item);
        }
        items
    }

    async fn stop_remote_group(
        self: &Arc<Self>,
        machine: &str,
        targets: &[StopTarget],
        request: &StopRequest,
        admitted: oneshot::Sender<Vec<(usize, wire::StopAcceptedItem)>>,
    ) -> Vec<wire::StopItem> {
        let (send, mut notice) = oneshot::channel();
        let final_reply = self.forward_stop_group(
            machine,
            targets,
            request,
            Box::new(move |result| {
                let _ = send.send(result);
            }),
        );
        tokio::pin!(final_reply);
        let mut admitted = Some(admitted);
        let mut report = |accepted: wire::BatchStopAccepted| {
            if let Ok(items) = self.project_remote_stop_items(targets, accepted.items, |item| {
                (&mut item.target, &mut item.agent)
            }) && items.iter().all(|item| {
                !matches!(item.outcome, wire::StopAcceptance::Accepted) || item.agent.is_some()
            }) && let Some(admitted) = admitted.take()
            {
                let _ = admitted.send(
                    targets
                        .iter()
                        .map(|target| target.index)
                        .zip(items)
                        .collect(),
                );
            }
        };
        let result = tokio::select! {
            biased;
            Ok(accepted) = &mut notice => {
                report(accepted);
                final_reply.await
            }
            result = &mut final_reply => {
                if let Ok(accepted) = notice.try_recv() {
                    report(accepted);
                }
                result
            },
        };
        let items = result
            .and_then(|result| {
                self.project_remote_stop_items(targets, result.items, |item| {
                    (&mut item.target, &mut item.agent)
                })
            })
            .unwrap_or_else(|error| {
                targets
                    .iter()
                    .map(|target| target.failed(error.clone()))
                    .collect()
            });
        if let Some(admitted) = admitted {
            let _ = admitted.send(
                targets
                    .iter()
                    .zip(&items)
                    .map(|(target, item)| (target.index, item.clone().into()))
                    .collect(),
            );
        }
        items
    }

    async fn forward_stop_group(
        self: &Arc<Self>,
        machine: &str,
        targets: &[StopTarget],
        request: &StopRequest,
        notice: StopNotice,
    ) -> Result<wire::BatchStopResult, ErrorBody> {
        let check_call = || {
            if request.cancel.is_requested() {
                return Err(ErrorBody::new(
                    Reason::Cancelled,
                    "The stop was cancelled before execution",
                ));
            }
            api::effect_time_left(request.deadline)
        };
        check_call()?;
        let from_name = if request.explicit {
            self.ensure_machine_route(machine, &request.caller).await?;
            sender_from(&request.caller, self.caller_name(&request.caller)).from_name
        } else {
            None
        };
        let selection = wire::StopSelection::Targets {
            targets: targets
                .iter()
                .map(|target| wire::AgentTarget::Reference(api::wire_ref(&target.reference)))
                .collect(),
        };
        let forward = wire::ForwardParams {
            route: Vec::new(),
            caller: request.caller.clone(),
            request: wire::ForwardRequest::Call(api::call::<wire::AgentStop>(wire::StopArgs {
                selection,
            })),
            time_left_ms: None,
            from_name,
            start_result: None,
        };
        check_call()?;
        let result = self
            .call_peer_reporting(
                machine,
                forward,
                request.deadline.map(Into::into),
                Some(CallProgress::StopAccepted(notice)),
            )
            .await?;
        api_v1::decode_arguments(result).map_err(api::received_error)
    }

    fn project_remote_stop_items<T>(
        &self,
        targets: &[StopTarget],
        mut items: Vec<T>,
        mut fields: impl FnMut(&mut T) -> (&mut wire::AgentTarget, &mut Option<wire::AgentLabel>),
    ) -> Result<Vec<T>, ErrorBody> {
        if targets.len() != items.len() {
            return Err(ErrorBody::refused("The machine reported a different agent"));
        }
        for (target, item) in targets.iter().zip(&mut items) {
            let (reference, label) = fields(item);
            let expected = api::wire_ref(&target.reference);
            if !matches!(reference, wire::AgentTarget::Reference(reference) if *reference == expected)
                || label
                    .as_ref()
                    .is_some_and(|agent| agent.reference != expected)
            {
                return Err(ErrorBody::refused("The machine reported a different agent"));
            }
            *reference = target.target.clone();
            if let Some(agent) = label {
                agent.address = self.agent_address(&target.reference)?;
            } else {
                *label = target.agent.clone().map(api::wire_label);
            }
        }
        Ok(items)
    }
}

fn error_label(error: &ErrorBody) -> Option<&AgentLabel> {
    match error.data.agents.as_slice() {
        [agent] => Some(agent),
        _ => None,
    }
}

fn failed_item(
    target: wire::AgentTarget,
    agent: Option<wire::AgentLabel>,
    error: ErrorBody,
) -> wire::StopItem {
    wire::StopItem {
        target,
        agent,
        outcome: wire::StopOutcome::Failed {
            error: api::project_error(error),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use facade_base::api_v1::{encode_line, keeper};
    use facade_base::model::agent::{
        AgentState, AgentsUpdate, HowEnded, ManagedAgentState, ToolsReason, ToolsState,
    };
    use facade_base::process::ProcessState;
    use facade_base::terminal::test_terminal;
    use facade_base::test_support::TestFolder;
    use facade_kernel::runtime::ToolsStage;
    use facade_kernel::runtime::test_support::{
        connect_keeper, holds_tools_to_the_end, report_exit, resume_on,
    };
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    use tokio::time::timeout;

    use super::*;
    use crate::test_support::{FIVE_SECONDS, MACHINE, daemon, exit_with, pixel, run_over};

    async fn reads_tools(agent: &AgentHandle, state: ToolsState) {
        timeout(FIVE_SECONDS, async {
            while agent.info().tools_state != state {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the actor publishes the tools reading");
    }

    async fn keeper_stop_and_relay_loss(refused: bool, disconnect_before_reply: bool) {
        let folder = TestFolder::new("keeper-stop-and-relay-loss");
        let daemon = daemon(&folder).await;
        let (agent, _cli) = pixel(&daemon, None, true).await;
        let runs = agent.runs().unwrap();
        let mut relay = runs.hold_tools_connection(runs.input_run(), ToolsStage::Listed);
        assert!(relay.is_some());
        reads_tools(&agent, ToolsState::Available).await;

        let mut keeper = connect_keeper(&daemon.runtime).await;
        // DAPI-13, DAPI-19: the stop's admission and its failure each publish the agent at once.
        let mut published = daemon.changes.subscribe();
        let stopped = tokio::spawn({
            let (daemon, agent) = (daemon.clone(), agent.clone());
            async move {
                let caller = Caller::Terminal {
                    machine_id: MACHINE.into(),
                };
                daemon
                    .accept_stop(&agent, Some(&caller), &Cancel::default(), None)?
                    .0
                    .wait()
                    .await
            }
        });
        let mut request = String::new();
        timeout(FIVE_SECONDS, keeper.read_line(&mut request))
            .await
            .expect("the keeper receives the stop")
            .unwrap();
        let request: Value = serde_json::from_str(&request).unwrap();
        assert_eq!(request["method"], keeper::methods::CALL);
        assert_eq!(request["params"]["op"], "agent.stop");
        assert!(agent.stop_projection().1);
        // What the run itself reports is published too, before the stop as running.
        let stopping = loop {
            let Ok(AgentsUpdate::Updated { agent }) = published.try_recv() else {
                panic!("the accepted stop is published before the keeper is asked");
            };
            if agent.process == ProcessState::Ended {
                break agent;
            }
        };
        assert_eq!(stopping.state, ManagedAgentState::Ended);
        assert_eq!(
            stopping.state_detail.and_then(|detail| detail.how),
            Some(HowEnded::Stopped)
        );
        assert!(stopping.exit.is_none());
        if disconnect_before_reply {
            drop(relay.take());
            assert!(holds_tools_to_the_end(runs));
        }
        let _refusing_peer = if refused {
            let error = crate::records::api::project_error(ErrorBody::refused(
                "the keeper refused the stop",
            ));
            let reply = json!({"jsonrpc": "2.0", "id": request["id"], "error": error});
            keeper
                .get_mut()
                .write_all(&encode_line(&reply))
                .await
                .unwrap();
            Some(keeper)
        } else {
            drop(keeper);
            None
        };
        let error = stopped.await.unwrap().expect_err("the stop failed");
        let restored = timeout(FIVE_SECONDS, async {
            loop {
                let Ok(AgentsUpdate::Updated { agent }) = published.recv().await else {
                    panic!("the agent stays listed");
                };
                if agent.process == ProcessState::Running {
                    break agent;
                }
            }
        })
        .await
        .expect("LIFE-12: the failed stop publishes the running agent again");
        assert_ne!(restored.state, ManagedAgentState::Ended);
        let (record, stop_pending) = agent.stop_projection();
        assert!(
            !stop_pending,
            "DAPI-13: a failed stop makes the run visible again"
        );
        assert_eq!(record.process, ProcessState::Running);
        drop(relay);
        if refused {
            assert_eq!(error.data.reason, Reason::Refused);
            reads_tools(&agent, ToolsState::Unavailable).await;
            let info = agent.info();
            assert_eq!(info.state, ManagedAgentState::Error);
            assert_eq!(info.tools_reason, Some(ToolsReason::Disconnected));
        } else {
            assert_eq!(error.data.reason, Reason::Unavailable);
            assert!(holds_tools_to_the_end(runs));
            assert_eq!(agent.info().tools_state, ToolsState::Available);
        }
        report_exit(&daemon.runtime, "a1", exit_with(0));
        run_over(&agent).await.remove().await;
    }

    /// DAPI-13, START-46: A refusal restores visibility and the actual reading of the live run.
    #[tokio::test]
    async fn start_46_a_keeper_refusal_releases_the_previous_tools_reading() {
        keeper_stop_and_relay_loss(true, false).await;
        keeper_stop_and_relay_loss(true, true).await;
    }

    /// START-46: The keeper may already be ending the CLI when its connection drops.
    #[tokio::test]
    async fn start_46_an_unconfirmed_stop_keeps_the_previous_tools_reading() {
        keeper_stop_and_relay_loss(false, false).await;
    }

    /// DAPI-21: Repeated waits share the queued run's natural exit, even after a new run is installed.
    #[tokio::test]
    async fn dapi_21_a_queued_natural_exit_keeps_its_label_through_resume() {
        let folder = TestFolder::new("queued-stop-exit");
        let daemon = daemon(&folder).await;
        let mut permits = Vec::new();
        for _ in 0..32 {
            permits.push(daemon.stops.slots.acquire_stop().await);
        }
        let (agent, _cli) = pixel(&daemon, None, false).await;
        let accept = || daemon.accept_stop(&agent, None, &Cancel::default(), None);
        let (ticket, accepted) = accept().unwrap();
        let (repeated, _) = accept().unwrap();
        assert_eq!(accepted.name, "Pixel");
        assert!(Arc::ptr_eq(&ticket, &repeated));
        tokio::task::yield_now().await;

        agent.rename("Renamed before exit".into(), &daemon.changes);
        let exit = exit_with(23);
        report_exit(&daemon.runtime, "a1", exit.clone());
        let _drained = run_over(&agent).await;
        let runs = agent.runs().unwrap();
        let (master, _next_cli) = test_terminal(80, 24).unwrap();
        let resumed = resume_on(runs, false, master).await.unwrap();
        let events = resumed.install().await.unwrap().mark_listed();
        daemon.follow_run(agent.clone(), events, false);
        let next_run = runs.input_run();
        assert_ne!(next_run, ticket.run);
        agent.rename("Replacement run".into(), &daemon.changes);

        assert!(ticket.pending());
        drop(permits);
        for waiting in [ticket, repeated] {
            let stopped = timeout(FIVE_SECONDS, waiting.wait())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(stopped.exit, exit);
            let label = stopped.label.unwrap();
            assert_eq!(label.name, "Renamed before exit");
            assert_eq!(label.state, AgentState::Ended);
        }
        let (run, record) = agent.installed_record();
        assert_eq!(run, Some(next_run));
        assert_eq!(record.name, "Replacement run");
        assert_eq!(record.process, ProcessState::Running);
        report_exit(&daemon.runtime, "a1", exit_with(0));
        run_over(&agent).await.remove().await;
    }
}
