//! DAPI-21: settle admission across machines before reporting the complete batch.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use facade_base::api_v1::{self, daemon as wire};
use facade_base::model::agent::{AgentKind, AgentLabel, AgentRef};
use facade_base::model::error::{ErrorBody, Reason};
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use crate::api;
use crate::network_operations::{QueriedAgents, require_person};
use crate::records::OperationTarget;
use crate::service::{CallProgress, StopNotice, agent_label_of, sender_from};
use crate::{Cancel, Daemon, effect_time_left};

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
            effect_time_left(request.deadline)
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
