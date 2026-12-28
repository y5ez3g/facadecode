//! LIFE-10 to LIFE-12: the daemon that holds a run owns its accepted stop.
//!
//! DAPI-21: settle admission across machines before reporting the complete batch.
//!
//! Deletes an agent's record and inbox before removing the agent from the list.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use facade_base::api_v1::{self, daemon as wire, daemon::Caller};
use facade_base::model::agent::{AgentKind, AgentLabel, AgentRef, ManagedAgent, Stopper};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::ssh::RemoteStart;
use facade_base::test_points::pause_for_test;
use facade_kernel::runtime::StopBy;
use tokio::sync::{Semaphore, oneshot};
use tokio::task::JoinSet;

use crate::control::Control;
use crate::network::{
    CallContext, CallProgress, OperationTarget, QueriedAgents, StopNotice, agent_label_of,
    require_person, sender_from,
};
use crate::records::api::Cancel;
use crate::records::{
    AgentHandle, RemovalCause, StopAnswer, StopTicket, StoppedRun, Work, WorkGuard, api, log,
};

/// LIFE-12: how many stops run at once. Starts and resumes have a limit of their own (START-63).
const STOP_LIMIT: usize = 32;

/// LIFE-15: who asks for a stop, as the run's state keeps it.
fn stopper(caller: &Caller) -> Stopper {
    match caller {
        Caller::Agent { agent, .. } => Stopper::agent(&api::agent_ref(agent.clone())),
        Caller::Terminal { .. } => Stopper::CommandLine,
        Caller::Ide { .. } => Stopper::VsCode,
    }
}

struct StopJob {
    agent: AgentHandle,
    caller: Caller,
    ticket: Arc<StopTicket>,
    _work: WorkGuard,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<StopJob>,
    dispatching: bool,
}

pub(super) struct StopQueue {
    queue: Mutex<Queue>,
    slots: Arc<Semaphore>,
}

impl StopQueue {
    pub(super) fn new() -> Self {
        Self {
            queue: Mutex::default(),
            slots: Arc::new(Semaphore::new(STOP_LIMIT)),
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

impl Control {
    /// DAPI-21: Admission is synchronous. Once it succeeds, the caller only owns its wait.
    fn accept_stop(
        self: &Arc<Self>,
        agent: &AgentHandle,
        caller: &Caller,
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
        let work = self.records.lifecycle().begin(Work::Stop).ok_or_else(|| {
            ErrorBody::new(Reason::Unavailable, "Facade Framework is shutting down")
        })?;
        let Some((ticket, accepted, new)) = agent.accept_stop(stopper(caller)) else {
            let address = self.network.agent_address(&agent.info().reference())?;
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
            caller: caller.clone(),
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
                job.agent.finish_stop(&job.ticket);
                job.ticket.settle(Ok(ended));
                continue;
            }
            let slots = self.stops.slots.clone();
            let slot = slots
                .acquire_owned()
                .await
                .expect("the stop semaphore stays open");
            let control = self.clone();
            tokio::spawn(async move {
                let _slot = slot;
                let result = control.execute_stop(&job).await;
                if let Err(error) = &result {
                    log(
                        "warn",
                        &format!("stop for #{} failed: {}", job.agent.id(), error.message),
                    );
                }
                job.ticket.settle(result);
                job.agent.finish_stop(&job.ticket);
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
        let stopper = job.ticket.stopper.clone();
        let by = if creator.is_some() && stopper.agent_ref() == creator {
            StopBy::Creator(stopper)
        } else {
            StopBy::Other(stopper)
        };
        let stopped = (job.agent.runs()?)
            .stop(job.ticket.run, by)
            .await
            .map_err(|error| self.network.with_agent_error(&job.agent, error))?;
        if !stopped.already_ended {
            log(
                "info",
                &format!(
                    "#{} stopped #{}",
                    sender_from(&job.caller, None).from,
                    job.agent.id()
                ),
            );
        }
        Ok(StoppedRun {
            exit: stopped.exit,
            label: self.network.agent_label(&job.agent),
        })
    }

    fn queued_exit(&self, job: &StopJob) -> Option<StoppedRun> {
        let record = job.agent.ended_before(&job.ticket)?;
        let exit = record.exit.clone().expect("the queued run ended");
        let label = self
            .network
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

impl Control {
    /// Stops the agents in `selection` on behalf of `caller`, each on its own machine.
    pub(crate) async fn stop(
        self: &Arc<Self>,
        caller: &wire::Caller,
        selection: wire::StopSelection,
        context: CallContext,
    ) -> Result<wire::BatchStopResult, ErrorBody> {
        let CallContext {
            mut cancel,
            deadline,
            incoming,
            progress,
        } = context;
        if incoming.is_some()
            && !matches!(&selection, wire::StopSelection::Targets { targets }
            if targets.iter().all(|target| matches!(target, wire::AgentTarget::Reference(reference)
                if reference.machine_id == self.records.machine_id())))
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
        let notice = progress.and_then(CallProgress::stop);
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
            let control = self.clone();
            let request = request.clone();
            jobs.spawn(async move {
                let result = if machine == control.records.machine_id() {
                    control.stop_local_group(&targets, &request, send).await
                } else {
                    control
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
                        .network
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
                } = self
                    .network
                    .query_scoped_agents(caller, scope, false, None)
                    .await?;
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
                let agent = self.network.local_target(
                    &request.caller,
                    &target.reference,
                    OperationTarget::Stop,
                )?;
                let address = self.network.agent_address(&target.reference)?;
                let (ticket, accepted) = self
                    .accept_stop(&agent, &request.caller, &request.cancel, request.deadline)
                    .map_err(|error| self.network.with_agent_error(&agent, error))?;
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
            self.network
                .open_route(machine, &request.caller, RemoteStart::WakeOnly)
                .await?;
            sender_from(&request.caller, self.records.caller_name(&request.caller)).from_name
        } else {
            None
        };
        let selection = wire::StopSelection::Targets {
            targets: targets
                .iter()
                .map(|target| wire::AgentTarget::Reference(api::wire_ref(&target.reference)))
                .collect(),
        };
        let call = api::call::<wire::AgentStop>(wire::StopArgs { selection });
        let forward = api::forward(&request.caller, call, from_name);
        check_call()?;
        let result = self
            .network
            .forward(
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
                agent.address = self.network.agent_address(&target.reference)?;
            } else {
                *label = target.agent.clone().map(api::wire_label);
            }
        }
        Ok(items)
    }

    /// Removes an agent: stops it first, as `caller` asked, then deletes its record with its inbox
    /// in one transaction, then its actor, run, screen and run folders.
    pub(crate) async fn remove(
        self: &Arc<Self>,
        agent: &AgentHandle,
        caller: &Caller,
    ) -> Result<(), ErrorBody> {
        let changing = agent.lock_run_change().await;
        if agent.exit().is_some() {
            return self.remove_stopped(agent, RemovalCause::Removed).await;
        }
        let stop = match self.accept_stop(agent, caller, &Cancel::default(), None) {
            Ok((stop, _)) => stop,
            Err(error) if error.data.reason == Reason::Ended && agent.exit().is_some() => {
                return self.remove_stopped(agent, RemovalCause::Removed).await;
            }
            Err(error) => return Err(error),
        };
        drop(changing);
        stop.wait().await?;
        let _changing = agent.lock_run_change().await;
        if agent.run() != Some(stop.run) {
            return Err(ErrorBody::agent_unavailable(agent.id()));
        }
        self.remove_stopped(agent, RemovalCause::Removed).await
    }

    /// Expires stopped records under the same run lock that protects a resume.
    pub(crate) async fn expire_agents(self: &Arc<Self>, before: &str) {
        let expired =
            |agent: &AgentHandle| agent.exit().is_some_and(|exit| exit.at.as_str() < before);
        for agent in self.records.agents().into_iter().filter(expired) {
            let _changing = agent.lock_run_change().await;
            if expired(&agent)
                && self.records.agent(agent.id()).is_some()
                && let Err(error) = self.remove_stopped(&agent, RemovalCause::Expired).await
            {
                log(
                    "warn",
                    &format!("could not expire agent {}: {}", agent.id(), error.message),
                );
            }
        }
    }

    /// Removes the record and files of an agent whose run lock the caller holds.
    async fn remove_stopped(
        &self,
        agent: &AgentHandle,
        cause: RemovalCause,
    ) -> Result<(), ErrorBody> {
        let id = agent.id().to_string();
        let drained = agent.runs()?.wait_drained().await?;
        let (store, deleted) = (self.records.store().clone(), id.clone());
        api::blocking(move || store.delete(&deleted, Some(cause))).await?;
        pause_for_test("after-record-delete");
        if self.records.unlist(&id).is_some() {
            agent.removed();
        }
        drained.remove().await;
        // The transaction deleted the inbox already: nothing to tell watchers.
        self.bus.drop_inbox(&id, Vec::new());
        Ok(())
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
    use std::{future::poll_fn, task::Poll, time::Duration};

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
    use crate::control::startup_slots::StartupWait;
    use crate::test_support::{FIVE_SECONDS, MACHINE, control, exit_with, pixel, run_over};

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
        let control = control(&folder).await;
        let (agent, _cli) = pixel(&control, None, true).await;
        let runs = agent.runs().unwrap();
        let mut relay = runs.hold_tools_connection(runs.input_run(), ToolsStage::Listed);
        assert!(relay.is_some());
        reads_tools(&agent, ToolsState::Available).await;

        let mut keeper = connect_keeper(&control.runtime).await;
        // DAPI-13, DAPI-19: the stop's admission and its failure each publish the agent at once.
        let mut published = control.records.subscribe();
        let stopped = tokio::spawn({
            let (control, agent) = (control.clone(), agent.clone());
            async move {
                let caller = Caller::Terminal {
                    machine_id: MACHINE.into(),
                };
                control
                    .accept_stop(&agent, &caller, &Cancel::default(), None)?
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
        report_exit(&control.runtime, "a1", exit_with(0));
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

    #[tokio::test]
    async fn life_12_at_most_thirty_two_stops_hold_a_place() {
        let folder = TestFolder::new("stop-slots");
        let control = control(&folder).await;
        let slots = &control.stops.slots;
        let mut held = Vec::new();
        for _ in 0..32 {
            held.push(slots.clone().acquire_owned().await.unwrap());
        }
        let extra = slots.clone().acquire_owned();
        tokio::pin!(extra);
        poll_fn(|cx| {
            assert!(extra.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        let launch = control
            .startup_slots
            .acquire(true, StartupWait::default(), control.records.lifecycle())
            .await;
        assert!(launch.is_ok(), "the start pool is independent");
        drop(held.pop());
        let _granted = extra.await.unwrap();
    }

    /// DAPI-21: Repeated waits share the queued run's natural exit, even after a new run is installed.
    #[tokio::test]
    async fn dapi_21_a_queued_natural_exit_keeps_its_label_through_resume() {
        let folder = TestFolder::new("queued-stop-exit");
        let control = control(&folder).await;
        let mut permits = Vec::new();
        for _ in 0..32 {
            permits.push(control.stops.slots.clone().acquire_owned().await.unwrap());
        }
        let (agent, _cli) = pixel(&control, None, false).await;
        let caller = Caller::Terminal {
            machine_id: MACHINE.into(),
        };
        let accept = || control.accept_stop(&agent, &caller, &Cancel::default(), None);
        let (ticket, accepted) = accept().unwrap();
        let (repeated, _) = accept().unwrap();
        assert_eq!(accepted.name, "Pixel");
        assert!(Arc::ptr_eq(&ticket, &repeated));
        tokio::task::yield_now().await;

        agent.rename("Renamed before exit".into());
        let exit = exit_with(23);
        report_exit(&control.runtime, "a1", exit.clone());
        let _drained = run_over(&agent).await;
        let runs = agent.runs().unwrap();
        let (master, _next_cli) = test_terminal(80, 24).unwrap();
        let resumed = resume_on(runs, false, master).await.unwrap();
        let events = resumed.install().await.unwrap().mark_listed();
        control.follow_run(agent.clone(), events, false);
        let next_run = runs.input_run();
        assert_ne!(next_run, ticket.run);
        agent.rename("Replacement run".into());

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
        report_exit(&control.runtime, "a1", exit_with(0));
        run_over(&agent).await.remove().await;
    }

    /// An agent whose record the store does not delete stays as it was: listed, with its screen.
    #[tokio::test]
    async fn an_agent_whose_record_is_not_deleted_stays_listed_with_its_screen() {
        let folder = TestFolder::new("removal-refused-by-store");
        let control = control(&folder).await;
        let (agent, _cli) = pixel(&control, None, false).await;
        let screen = folder.join("framework").join("screens").join("a1");
        report_exit(&control.runtime, "a1", exit_with(0));
        let _drained = run_over(&agent).await;
        assert!(screen.is_dir());

        let caller = Caller::Terminal {
            machine_id: MACHINE.into(),
        };
        let mut published = control.records.subscribe();
        control.records.store().set_read_only(true);
        let refused = control.remove(&agent, &caller).await;
        assert_eq!(refused.unwrap_err().data.reason, Reason::Internal);
        assert!(control.records.agent("a1").is_some());
        assert!(screen.is_dir());
        while let Ok(update) = published.try_recv() {
            assert!(matches!(update, AgentsUpdate::Updated { .. }), "{update:?}");
        }

        control.records.store().set_read_only(false);
        control.remove(&agent, &caller).await.unwrap();
        assert!(control.records.agent("a1").is_none());
        assert!(!screen.exists());
    }
}
