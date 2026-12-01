//! Resolves targets in the caller's machine view and forwards only exact references.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use facade_base::address::selector::{
    AgentAddress, AgentKey, parse_agent_address, parse_machine_selector,
};
use facade_base::api_v1::daemon::Caller;
use facade_base::api_v1::{Operation, daemon as wire};
use facade_base::model::machine::MachineQueryResult;
use facade_base::model::machine::MachineState;
use facade_base::{
    jsonrpc::decode_arguments,
    model::error::{ErrorBody, Reason},
};
use facade_base::{
    model::agent::AgentRef,
    model::machine::{ExecutionOutcome, MachineIdentity, MachineQueryStatus, Unavailable},
};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::api;
use crate::machine_service::{machine_address_part, offline_machine, project_machine_query};
use crate::network::{RequestFailure, START_RECEIPT_WAIT, TargetReply, TargetRequest};
use crate::records::{self, LookupCandidate, OperationTarget, Reach};
use crate::server::{Watch, WatchChange, WhenFull};
use crate::{Cancel, Daemon};

/// How long a query waits for what an awake machine answers: its agent records and session labels,
/// and a person's listing of its CLIs. Waking a machine has no such limit. A remote login
/// environment alone may take 3 seconds, and a relay adds two hops, so 10 seconds leaves room.
pub(crate) const LIST_DEADLINE: Duration = Duration::from_secs(10);
/// The part of a query's time kept for reading records from machines that are already awake.
const RECORDS_TIME: Duration = Duration::from_secs(1);

/// The queries that can wake the machines they ask.
#[derive(Clone, Copy)]
pub(crate) enum Query {
    /// `facade status`: what each machine can start.
    Status,
    /// The CLIs one machine can start, as a start without a CLI lists them.
    Clis,
    /// The ended agents and saved sessions to resume.
    Resume,
    /// The running agents on every reachable machine.
    Agents,
}

impl Query {
    /// Whether `caller`'s query wakes each sleeping machine it asks. Such a wake starts the
    /// Facade Framework installed there and never installs or upgrades it
    /// ([`crate::network::Network::wake_installed_route`]): a query never installs. Only what
    /// makes an agent run on a machine, a start there or a resume onto it over the direct
    /// connection, may install ([`Daemon::ensure_route_to_run`]). A person's
    /// status, CLI listing and resume wake the machines, and so does a model's list of every
    /// machine's agents, which also shows what each can start. A person's or an editor's list of
    /// running agents leaves sleeping machines asleep, since they run none, as do the editor's
    /// other queries. A query that names one machine wakes it this way for any caller.
    pub(crate) fn wakes(self, caller: &Caller) -> bool {
        match self {
            Self::Status | Self::Clis | Self::Resume => matches!(caller, Caller::Terminal { .. }),
            Self::Agents => matches!(caller, Caller::Agent { .. }),
        }
    }
}

type SessionNames = BTreeMap<wire::AgentRef, String>;

pub(crate) struct QueriedAgents {
    pub(crate) agents: Vec<LookupCandidate>,
    pub(crate) machines: Vec<MachineQueryResult>,
    session_names: SessionNames,
}

impl Daemon {
    pub(crate) async fn addressed_agent(
        self: &Arc<Self>,
        caller: &Caller,
        target: wire::AgentTarget,
        operation: OperationTarget,
    ) -> Result<AgentRef, ErrorBody> {
        let input = match target {
            wire::AgentTarget::Reference(reference) => return Ok(api::agent_ref(reference)),
            wire::AgentTarget::Selector(agent) => agent,
        };
        let parsed = parse_agent_address(&input)
            .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
        let reach = Reach::from(caller);
        let resolve = |key: AgentKey<'_>, rows: &[LookupCandidate]| {
            records::lookup(key, &reach, operation, rows)
        };
        match parsed {
            AgentAddress::Local(key) => {
                let QueriedAgents {
                    agents: rows,
                    machines,
                    ..
                } = self.reachable_lookup_records(caller).await?;
                let found = resolve(key, &rows);
                if found
                    .as_ref()
                    .is_err_and(|error| error.data.reason == Reason::NotFound)
                    && let Some(error) = unanswered_lookup(&machines)
                {
                    return Err(error);
                }
                found.map_err(|error| name_unsearched(error, &input, &machines))
            }
            AgentAddress::Qualified {
                agent,
                machine,
                literal_name,
            } => {
                let target = match self.select_machine(machine) {
                    Ok(target) => target,
                    Err(error)
                        if error.data.reason == Reason::NotFound && literal_name.is_some() =>
                    {
                        let literal = AgentKey::Name(literal_name.expect("literal name"));
                        let QueriedAgents {
                            agents: rows,
                            machines,
                            ..
                        } = self.reachable_lookup_records(caller).await?;
                        let found = resolve(literal, &rows);
                        if found
                            .as_ref()
                            .is_err_and(|error| error.data.reason == Reason::NotFound)
                            && let Some(error) = unanswered_lookup(&machines)
                        {
                            return Err(error);
                        }
                        return found;
                    }
                    Err(error) => return Err(error),
                };
                if let AgentKey::Number(number) = agent {
                    return Ok(AgentRef {
                        agent_id: number.to_owned(),
                        machine_id: target.machine_id,
                    });
                }
                let selected = self
                    .query_agents(caller, Some(&target.machine_id), false, false)
                    .await?
                    .agents;
                let Some(literal) = literal_name else {
                    return resolve(agent, &selected);
                };
                let QueriedAgents {
                    agents: rows,
                    machines,
                    ..
                } = self.reachable_lookup_records(caller).await?;
                let literal = AgentKey::Name(literal);
                if let Some(error) = unanswered_lookup(&machines)
                    && resolve(literal, &rows)
                        .is_err_and(|error| error.data.reason == Reason::NotFound)
                {
                    return Err(error);
                }
                records::lookup_matches(
                    AgentKey::Name(&input),
                    &reach,
                    operation,
                    selected
                        .iter()
                        .filter(|candidate| candidate.matches(agent))
                        .chain(rows.iter().filter(|candidate| candidate.matches(literal))),
                )
            }
        }
    }

    async fn reachable_lookup_records(
        self: &Arc<Self>,
        caller: &Caller,
    ) -> Result<QueriedAgents, ErrorBody> {
        let rows = self
            .probe_machine_queries(None, caller, false, None)
            .await?;
        self.read_agent_records(caller, rows, false, false, None)
            .await
    }

    /// The agent records of `machine`, or of every machine this one knows. Another named machine
    /// is woken first with the build it has; for a resume onto it (`may_install`), as a start
    /// would, which can install there.
    pub(crate) async fn query_agents(
        self: &Arc<Self>,
        caller: &Caller,
        machine: Option<&str>,
        active: bool,
        may_install: bool,
    ) -> Result<QueriedAgents, ErrorBody> {
        if let Some(machine) = machine
            && machine != self.machine_id
        {
            if may_install {
                self.ensure_route_to_run(machine, caller).await?;
            } else {
                self.ensure_machine_route(machine, caller).await?;
            }
        }
        let rows: Vec<_> = self
            .public_machines()?
            .into_iter()
            .filter(|row| machine.is_none_or(|id| row.machine_id == id))
            .map(|row| machine_query_result(row, MachineQueryStatus::Unavailable))
            .collect();
        if let Some(id) = machine.filter(|_| rows.is_empty()) {
            return Err(self.machine_failure(
                id,
                ErrorBody::new(
                    Reason::Unavailable,
                    "the selected machine is no longer connected",
                ),
            ));
        }
        self.read_agent_records(caller, rows, active, machine.is_some(), None)
            .await
    }

    /// A scope query can wait for saved routes. Only `wake` wakes the sleeping ones. With `until`,
    /// it answers by then with the machines that answered and names the others.
    pub(crate) async fn query_scoped_agents(
        self: &Arc<Self>,
        caller: &Caller,
        scope: wire::Scope,
        wake: bool,
        until: Option<Instant>,
    ) -> Result<QueriedAgents, ErrorBody> {
        let machine = match scope {
            wire::Scope::Reachable => None,
            wire::Scope::Local => Some(self.machine_id.clone()),
            wire::Scope::Machine { machine } => self.machine_for(Some(&machine))?,
        };
        if machine.as_deref() == Some(self.machine_id.as_str()) {
            return self
                .query_agents(caller, Some(&self.machine_id), true, false)
                .await;
        }
        // Waking stops early enough to leave the answered machines time to send their records.
        let wake_until = until.map(|until| until.checked_sub(RECORDS_TIME).unwrap_or(until));
        let rows = self
            .probe_machine_queries(machine.as_deref(), caller, wake, wake_until)
            .await?;
        self.read_agent_records(caller, rows, true, false, until)
            .await
    }

    /// Establishes the reachable routes and records each attempt's result. With `wake`, each
    /// sleeping machine wakes as a query wakes it ([`Query::wakes`]).
    ///
    /// With `until`, a machine whose attempt has not finished by then is reported as not answering
    /// in time, and the others are returned.
    pub(crate) async fn probe_machine_queries(
        &self,
        machine: Option<&str>,
        caller: &Caller,
        wake: bool,
        until: Option<Instant>,
    ) -> Result<Vec<MachineQueryResult>, ErrorBody> {
        let candidates: Vec<_> = machine
            .map_or_else(|| self.network.query_machines(), |id| vec![id.to_owned()])
            .into_iter()
            .filter(|id| *id != self.machine_id)
            .collect();
        let mut jobs = JoinSet::new();
        for id in candidates.iter().cloned() {
            let network = self.network.clone();
            let caller = caller.clone();
            jobs.spawn(async move {
                let result = if wake {
                    network.wake_installed_route(&id, &caller).await
                } else {
                    network.probe_route(&id, &caller).await
                };
                let result = result.map_err(api::received_error);
                (id, result)
            });
        }
        let mut probes = BTreeMap::new();
        loop {
            let next = match until {
                Some(until) => match tokio::time::timeout_at(until, jobs.join_next()).await {
                    Ok(next) => next,
                    Err(_) => break,
                },
                None => jobs.join_next().await,
            };
            let Some(job) = next else { break };
            let (id, result) = job.map_err(ErrorBody::internal)?;
            probes.insert(id, result);
        }
        // Dropping the set abandons the unfinished attempts' waits; the attempts end on their own.
        drop(jobs);
        let late: Vec<_> = candidates
            .into_iter()
            .filter(|id| !probes.contains_key(id))
            .collect();
        for id in &late {
            probes.insert(
                id.clone(),
                Err(ErrorBody::new(
                    Reason::Unavailable,
                    "the machine did not answer within the call's time",
                )),
            );
        }
        let visible = self.machine_identities()?;
        let mut rows = self.public_machines()?;
        // The first table exchange can expose additional live destinations. A remembered
        // destination without a current row still gets an outcome for its passive probe.
        rows.retain(|row| {
            machine.is_none_or(|id| row.machine_id == id)
                && (row.machine_id == self.machine_id
                    || row.state == wire::MachineState::Online
                    || probes.contains_key(&row.machine_id))
        });
        let missing: Vec<_> = probes
            .keys()
            .filter(|id| !rows.iter().any(|row| row.machine_id == **id))
            .collect();
        for id in missing {
            rows.push(offline_machine(MachineIdentity {
                machine_id: id.clone(),
                name: self.network.kept_name(id).unwrap_or_else(|| id.clone()),
            }));
        }
        Ok(rows
            .into_iter()
            .map(|row| {
                let mut result = machine_query_result(row, MachineQueryStatus::Unavailable);
                if result.state != MachineState::Online
                    && let Some(probe) = probes.get(&result.machine_id)
                {
                    project_machine_query(&mut result, &visible);
                    if let Err(error) = probe {
                        observe_probe_failure(&mut result, error);
                        if late.contains(&result.machine_id) {
                            result.status = MachineQueryStatus::TimedOut;
                        }
                    } else {
                        result.state = MachineState::Unreachable;
                        result.error =
                            Some("the machine disconnected before it could be queried".into());
                    }
                }
                result
            })
            .collect())
    }

    async fn read_agent_records(
        self: &Arc<Self>,
        caller: &Caller,
        rows: Vec<MachineQueryResult>,
        active: bool,
        strict: bool,
        until: Option<Instant>,
    ) -> Result<QueriedAgents, ErrorBody> {
        let visible = self.machine_identities()?;
        let mut jobs = JoinSet::new();
        let base = Instant::now() + LIST_DEADLINE;
        let deadline = until.map_or(base, |until| base.min(until));
        let mut agents = Vec::new();
        let mut machines = BTreeMap::new();
        let include_sessions = active && matches!(caller, Caller::Terminal { .. });
        for mut result in rows {
            if result.machine_id == self.machine_id {
                result.status = MachineQueryStatus::Answered;
                agents = if active {
                    self.local_agent_records(caller, true)?
                } else {
                    // The selector checks reach and reports refusals without target details.
                    self.agents()
                        .iter()
                        .map(|agent| self.lookup_candidate(agent))
                        .collect::<Result<_, _>>()?
                };
            } else if result.state == MachineState::Online || strict {
                let daemon = self.clone();
                let id = result.machine_id.clone();
                let request = wire::ForwardParams {
                    route: Vec::new(),
                    caller: caller.clone(),
                    request: wire::ForwardRequest::Call(api::call::<wire::InternalAgentRecords>(
                        wire::InternalAgentRecordsArgs { active },
                    )),
                    time_left_ms: None,
                    from_name: None,
                    start_result: None,
                };
                jobs.spawn(async move {
                    let result = daemon
                        .network
                        .call_with_receipt(&id, request, Some(deadline))
                        .await;
                    (id, result)
                });
            }
            machines.insert(result.machine_id.clone(), result);
        }
        let mut session_names = if include_sessions {
            self.session_names(&agents, deadline).await
        } else {
            SessionNames::new()
        };
        while let Some(task) = jobs.join_next().await {
            let (id, reply) = task.map_err(ErrorBody::internal)?;
            let row = machines.get_mut(&id).expect("each active query has a row");
            match reply {
                Ok((value, received_at)) => match observe_agent_reply(row, value, received_at) {
                    Ok(records) => {
                        for record in records
                            .into_iter()
                            .filter(|record| record.agent.reference.machine_id == id)
                        {
                            if include_sessions && let Some(name) = record.session_name {
                                session_names.insert(record.agent.reference.clone(), name);
                            }
                            agents.push(LookupCandidate {
                                info: record.agent,
                                has_rule: record.has_rule,
                            });
                        }
                    }
                    Err(error) if strict => return Err(self.machine_failure(&id, error)),
                    Err(error) => row.error = Some(error.message),
                },
                Err(error) if strict => {
                    return Err(self.machine_failure(&id, api::received_error(error.into())));
                }
                Err(error) => {
                    row.status = match &error {
                        RequestFailure::TimedOut(_) => MachineQueryStatus::TimedOut,
                        RequestFailure::Unreachable(_) => MachineQueryStatus::Unavailable,
                        RequestFailure::Failed(_, _) => MachineQueryStatus::Error,
                    };
                    let error: facade_base::api_v1::ErrorBody = error.into();
                    row.error = Some(error.message);
                }
            }
        }
        for candidate in &mut agents {
            let agent = &mut candidate.info;
            let machine = machine_address_part(&agent.reference.machine_id, &visible)?;
            agent.address = facade_base::address::selector::format_agent_address(
                &agent.reference.agent_id,
                &machine,
            );
        }
        Ok(QueriedAgents {
            agents,
            machines: machines.into_values().collect(),
            session_names,
        })
    }

    pub(crate) async fn session_names(
        self: &Arc<Self>,
        agents: &[LookupCandidate],
        deadline: Instant,
    ) -> SessionNames {
        let mut names = SessionNames::new();
        for candidate in agents {
            let reference = &candidate.info.reference;
            let Some(session) = candidate.info.session.as_deref() else {
                continue;
            };
            let Some(agent) = self.get_agent(&reference.agent_id) else {
                continue;
            };
            let info = agent.info();
            if info.session.as_deref() != Some(session) {
                continue;
            }
            match tokio::time::timeout_at(deadline, self.native_session_name(&agent, &info)).await {
                Ok(Some(name)) => {
                    names.insert(reference.clone(), name);
                }
                Ok(None) => {}
                Err(_) => break,
            }
        }
        names
    }

    pub(crate) fn local_agent_records(
        &self,
        caller: &Caller,
        active: bool,
    ) -> Result<Vec<LookupCandidate>, ErrorBody> {
        let reach = Reach::from(caller);
        self.agents()
            .iter()
            .filter(|agent| {
                let info = agent.info();
                reach.reaches(&info)
                    && (!active || info.process == facade_base::process::ProcessState::Running)
            })
            .map(|agent| self.lookup_candidate(agent))
            .collect()
    }

    pub(crate) async fn list_active_agents(
        self: &Arc<Self>,
        caller: &Caller,
        machine: Option<&str>,
    ) -> Result<wire::AgentListResult, ErrorBody> {
        let machine = self.machine_for(machine)?;
        Ok(agent_list_result(
            self.query_agents(caller, machine.as_deref(), true, false)
                .await?,
        ))
    }

    pub(crate) async fn list_scoped_agents(
        self: &Arc<Self>,
        caller: &Caller,
        scope: wire::Scope,
        until: Option<Instant>,
    ) -> Result<wire::AgentListResult, ErrorBody> {
        if let wire::Scope::Machine { machine } = scope {
            return self.list_active_agents(caller, Some(&machine)).await;
        }
        let wake = scope == wire::Scope::Reachable && Query::Agents.wakes(caller);
        Ok(agent_list_result(
            self.query_scoped_agents(caller, scope, wake, until).await?,
        ))
    }

    pub(crate) fn machine_for(&self, selector: Option<&str>) -> Result<Option<String>, ErrorBody> {
        selector
            .map(|selector| {
                self.select_machine(machine_selector(selector)?)
                    .map(|row| row.machine_id)
            })
            .transpose()
    }

    pub(crate) async fn network_call<O: Operation>(
        &self,
        target: &str,
        caller: &Caller,
        args: O::Args,
        time_left: Option<Duration>,
    ) -> Result<Value, ErrorBody> {
        self.forward_call(target, caller, api::call::<O>(args), None, None, time_left)
            .await
    }

    pub(crate) async fn forward_call(
        &self,
        target: &str,
        caller: &Caller,
        call: wire::CallParams,
        from_name: Option<String>,
        start_result: Option<wire::MessageRef>,
        time_left: Option<Duration>,
    ) -> Result<Value, ErrorBody> {
        let request = wire::ForwardParams {
            route: Vec::new(),
            caller: caller.clone(),
            request: wire::ForwardRequest::Call(call),
            time_left_ms: None,
            from_name,
            start_result,
        };
        let deadline = time_left.map(|left| tokio::time::Instant::now() + left);
        self.call_peer(target, request, deadline).await
    }

    pub(crate) async fn forward_start_receipt(
        &self,
        target: &str,
        caller: &Caller,
        call: wire::CallParams,
    ) -> Result<Value, ErrorBody> {
        let deadline = Instant::now() + START_RECEIPT_WAIT;
        let receipt = async {
            // An expired start only reads its receipt there and starts nothing, so it only wakes.
            self.ensure_machine_route(target, caller).await?;
            self.call_peer(
                target,
                wire::ForwardParams {
                    route: Vec::new(),
                    caller: caller.clone(),
                    request: wire::ForwardRequest::Call(call),
                    time_left_ms: Some(0),
                    from_name: None,
                    start_result: None,
                },
                Some(deadline),
            )
            .await
        };
        // A v1 peer that rejects the expired forward could still have the original receipt.
        match tokio::time::timeout_at(deadline, receipt).await {
            Ok(Ok(value)) => return Ok(value),
            Ok(Err(error)) if error.data.reason == Reason::OperationTimeout => return Err(error),
            _ => {}
        }
        let mut error = ErrorBody::new(
            Reason::Unavailable,
            "The original start's outcome is unknown. Check the destination's agent list before repeating it.",
        );
        error.data.unavailable = Some(Unavailable {
            execution: ExecutionOutcome::OutcomeUnknown,
            machine: None,
            window: None,
            matches: Vec::new(),
            unanswered: Vec::new(),
        });
        Err(self.machine_failure(target, error))
    }

    pub(crate) async fn call_peer(
        &self,
        target: &str,
        request: wire::ForwardParams,
        deadline: Option<tokio::time::Instant>,
    ) -> Result<Value, ErrorBody> {
        facade_base::perf_mark!("c6.request.sent", target);
        let answer = self
            .network
            .call_with_receipt(target, request, deadline)
            .await;
        facade_base::perf_mark!("c6.request.answer", target);
        answer.map(|(value, _)| value).map_err(|failure| {
            let error = self.project_remote_error(api::received_error(failure.into()));
            if error.data.unavailable.is_some() || error.data.ssh_interaction.is_some() {
                self.machine_failure(target, error)
            } else {
                error
            }
        })
    }

    pub(crate) async fn serve_target(self: &Arc<Self>, request: TargetRequest) {
        let TargetRequest {
            forward,
            cancelled,
            reply,
        } = request;
        let mut cancel = Cancel::of(cancelled);
        let caller = forward.caller;
        match forward.request {
            wire::ForwardRequest::Watch(params) => {
                let watch = match wire::decode_watch(params, wire::ClientKind::Machine) {
                    Ok(watch) => watch,
                    Err(error) => {
                        let _ = reply.send(TargetReply::Call(Err(error)));
                        return;
                    }
                };
                let viewer = crate::server::next_viewer();
                let Watch {
                    snapshot,
                    mut changes,
                } = match self.start_watch(&caller, watch, viewer, true).await {
                    Ok(watch) => watch,
                    Err(error) => {
                        let _ = reply.send(TargetReply::Call(Err(api::project_error(error))));
                        return;
                    }
                };
                let view = self.attach_binding(viewer);
                let (send, receive) = mpsc::channel(64);
                if reply
                    .send(TargetReply::Watch {
                        snapshot,
                        changes: receive,
                        view,
                    })
                    .is_ok()
                {
                    let copy = async {
                        while let Some(change) = changes.recv().await {
                            let change = match change {
                                WatchChange::Change(value) => Ok(value),
                                WatchChange::Ended(error) => Err(error),
                                WatchChange::Disconnect => {
                                    Err(api::error("unavailable", "the watch fell behind"))
                                }
                            };
                            let ended = change.is_err();
                            if send.send(change).await.is_err() || ended {
                                break;
                            }
                        }
                    };
                    tokio::select! {
                        () = copy => {},
                        () = cancel.requested() => {},
                        () = send.closed() => {},
                    }
                }
                self.end_viewer(viewer).await;
            }
            wire::ForwardRequest::Call(params) => {
                let outcome = match wire::decode_call(params, wire::ClientKind::Machine) {
                    Ok(call) => {
                        self.run_api_call(
                            &caller,
                            call,
                            WhenFull::Refuse,
                            cancel,
                            Some(crate::service::Forwarded {
                                from_name: forward.from_name,
                                start_result: forward.start_result,
                                remaining: forward.time_left_ms.map(Duration::from_millis),
                            }),
                            None,
                        )
                        .await
                    }
                    Err(error) => Err(error),
                };
                let _ = reply.send(TargetReply::Call(outcome));
            }
        }
    }
}

fn agent_list_result(
    QueriedAgents {
        agents,
        machines,
        mut session_names,
    }: QueriedAgents,
) -> wire::AgentListResult {
    let mut agents: Vec<_> = agents
        .iter()
        .map(|agent| match session_names.remove(&agent.info.reference) {
            Some(name) => records::list_row_with_session(&agent.info, Some(name)),
            None => records::list_row(&agent.info),
        })
        .collect();
    agents.sort_by(|a, b| {
        b.started_at
            .cmp(&a.started_at)
            .then_with(|| a.reference.cmp(&b.reference))
    });
    wire::AgentListResult {
        agents,
        machines: machines.into_iter().map(api::machine_query).collect(),
    }
}

fn observe_probe_failure(row: &mut MachineQueryResult, error: &ErrorBody) {
    let sleeping = error
        .data
        .machines
        .iter()
        .find(|machine| machine.state == MachineState::Sleeping);
    row.state = if sleeping.is_some_and(|machine| machine.machine_id == row.machine_id) {
        MachineState::Sleeping
    } else if error.data.reason == Reason::SshInteractionRequired {
        MachineState::SshInteractionRequired
    } else {
        MachineState::Unreachable
    };
    row.status = if row.state == MachineState::SshInteractionRequired {
        MachineQueryStatus::Unavailable
    } else {
        machine_query_failure(error)
    };
    row.error = Some(match sleeping {
        Some(machine) if machine.machine_id != row.machine_id => {
            format!("{} on the saved route is sleeping.", machine.name)
        }
        _ => error.message.clone(),
    });
}

/// A lookup by name or number alone does not wake machines. When it finds nothing, it names the
/// machines it did not search, sleeping or unreachable, in `machines` and in its message.
fn name_unsearched(
    mut error: ErrorBody,
    input: &str,
    machines: &[MachineQueryResult],
) -> ErrorBody {
    if error.data.reason != Reason::NotFound {
        return error;
    }
    let skipped: Vec<_> = machines
        .iter()
        .filter(|machine| machine.state != MachineState::Online)
        .collect();
    let unsearched: Vec<_> = skipped
        .iter()
        .map(|machine| crate::Unsearched {
            name: &machine.name,
            sleeping: machine.state == MachineState::Sleeping,
            error: machine.error.as_deref().or(machine.ssh_error.as_deref()),
        })
        .collect();
    if let Some(sentence) = crate::unsearched_machines(input, &unsearched) {
        error.message = format!("{}. {sentence}", error.message);
        error.data.machines = skipped.into_iter().cloned().collect();
    }
    error
}

fn unanswered_lookup(machines: &[MachineQueryResult]) -> Option<ErrorBody> {
    let unanswered: Vec<_> = machines
        .iter()
        .filter(|machine| {
            machine.state == MachineState::Online && machine.status != MachineQueryStatus::Answered
        })
        .map(|machine| MachineIdentity {
            machine_id: machine.machine_id.clone(),
            name: machine.name.clone(),
        })
        .collect();
    if unanswered.is_empty() {
        return None;
    }
    let mut error = ErrorBody::new(
        Reason::Unavailable,
        format!(
            "could not finish the lookup on {}",
            unanswered
                .iter()
                .map(|machine| machine.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    );
    error.data.unavailable = Some(facade_base::model::machine::Unavailable {
        execution: facade_base::model::machine::ExecutionOutcome::NotExecuted,
        machine: None,
        window: None,
        matches: Vec::new(),
        unanswered,
    });
    error.data.machines = machines
        .iter()
        .filter(|machine| machine.error.is_some())
        .cloned()
        .collect();
    Some(error)
}

fn observe_agent_reply(
    row: &mut MachineQueryResult,
    value: Value,
    received_at: SystemTime,
) -> Result<Vec<wire::AgentLookupCandidate>, ErrorBody> {
    row.last_seen = Some(facade_base::time::iso_time(received_at));
    let records = decode_arguments(value);
    row.status = if records.is_ok() {
        MachineQueryStatus::Answered
    } else {
        MachineQueryStatus::Error
    };
    records
}

pub(crate) fn machine_selector(
    text: &str,
) -> Result<facade_base::address::selector::MachineSelector<'_>, ErrorBody> {
    parse_machine_selector(text).map_err(|error| ErrorBody::invalid_argument(error.to_string()))
}

pub(crate) fn machine_query_result(
    machine: wire::MachineInfo,
    status: MachineQueryStatus,
) -> MachineQueryResult {
    MachineQueryResult {
        short_id: machine.short_id,
        machine_id: machine.machine_id,
        name: machine.name,
        selector: machine.selector,
        build: machine.build,
        state: match machine.state {
            wire::MachineState::Online => MachineState::Online,
            wire::MachineState::Connecting => MachineState::Connecting,
            wire::MachineState::Disconnected => MachineState::Disconnected,
            wire::MachineState::Sleeping => MachineState::Sleeping,
            wire::MachineState::Unreachable | wire::MachineState::Unknown => {
                MachineState::Unreachable
            }
            wire::MachineState::SshInteractionRequired => MachineState::SshInteractionRequired,
        },
        status,
        last_seen: machine.last_seen,
        ssh_error: machine.ssh_error,
        error: None,
    }
}

pub(crate) fn machine_query_failure(error: &ErrorBody) -> MachineQueryStatus {
    match error.data.reason {
        Reason::Unavailable => MachineQueryStatus::Unavailable,
        _ => MachineQueryStatus::Error,
    }
}

pub(crate) fn require_person(caller: &Caller) -> Result<(), ErrorBody> {
    if matches!(caller, Caller::Agent { .. }) {
        Err(ErrorBody::refused(
            "only a person can change machine connections",
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::UNIX_EPOCH;

    #[test]
    fn agent_list_replies_use_the_origin_receive_time() {
        let received_at = UNIX_EPOCH + Duration::from_secs(1_795_000_000);
        for (reply, status) in [
            (json!([]), MachineQueryStatus::Answered),
            (json!({}), MachineQueryStatus::Error),
        ] {
            let mut row = MachineQueryResult {
                machine_id: "peer".into(),
                short_id: "peer".into(),
                name: "gpu".into(),
                selector: "gpu".into(),
                build: None,
                state: MachineState::Online,
                status: MachineQueryStatus::Unavailable,
                last_seen: Some("2000-01-01T00:00:00.000Z".into()),
                ssh_error: None,
                error: None,
            };
            let result = observe_agent_reply(&mut row, reply, received_at);
            assert_eq!(row.status, status);
            assert_eq!(result.is_ok(), status == MachineQueryStatus::Answered);
            assert_eq!(
                row.last_seen,
                Some(facade_base::time::iso_time(received_at))
            );
        }
    }

    #[test]
    fn a_name_not_found_names_the_sleeping_machines_it_skipped() {
        let row = |name: &str, state| MachineQueryResult {
            machine_id: format!("{name}-id"),
            short_id: name.into(),
            name: name.into(),
            selector: name.into(),
            build: None,
            state,
            status: MachineQueryStatus::Unavailable,
            last_seen: None,
            ssh_error: None,
            error: None,
        };
        let not_found = || ErrorBody::new(Reason::NotFound, "no agent \"Later\" was found");
        let awake = [row("devbox", MachineState::Online)];
        let error = name_unsearched(not_found(), "Later", &awake);
        assert_eq!(error.message, "no agent \"Later\" was found");
        assert!(error.data.machines.is_empty());

        let one = [
            row("devbox", MachineState::Online),
            row("ssh-us", MachineState::Sleeping),
        ];
        let error = name_unsearched(not_found(), "Later", &one);
        assert_eq!(
            error.message,
            "no agent \"Later\" was found. ssh-us is sleeping and was not searched; use \
             Later@ssh-us, or run 'facade resume' to list the agents you can resume there"
        );
        assert_eq!(error.data.machines.len(), 1);

        let three = [
            row("ssh-us", MachineState::Sleeping),
            row("ssh-eu", MachineState::Sleeping),
            row("ssh-asia", MachineState::Sleeping),
        ];
        let error = name_unsearched(not_found(), "Later", &three);
        assert!(
            error.message.ends_with(
                "ssh-us, ssh-eu and ssh-asia are sleeping and were not searched; use an address \
                 such as Later@ssh-us, or run 'facade resume' to list the agents you can resume \
                 there"
            ),
            "{}",
            error.message
        );

        let mut relayed = row("ssh-us", MachineState::Unreachable);
        relayed.error = Some("Could not reach laptop: it is not connected.".into());
        let error = name_unsearched(not_found(), "us-pi", &[relayed]);
        assert_eq!(
            error.message,
            "no agent \"Later\" was found. ssh-us could not be searched: Could not reach \
             laptop: it is not connected"
        );
        assert_eq!(error.data.machines.len(), 1);

        let quiet = row("ssh-us", MachineState::Connecting);
        let error = name_unsearched(not_found(), "Later", &[quiet]);
        assert!(
            error
                .message
                .ends_with("ssh-us could not be searched: it could not be reached"),
            "{}",
            error.message
        );

        let refused = ErrorBody::new(Reason::Refused, "that agent is outside your creation tree");
        let error = name_unsearched(refused, "Later", &one);
        assert_eq!(error.message, "that agent is outside your creation tree");
    }

    /// The queries that wake: a person's status, CLI listing and resume, and a model's list of
    /// every machine's agents. The editor's queries leave sleeping machines asleep.
    #[test]
    fn a_query_wakes_the_machines_for_a_person_or_a_model_s_list() {
        let agent = wire::AgentRef {
            machine_id: "m".into(),
            agent_id: "a1".into(),
        };
        let person = Caller::Terminal {
            machine_id: "m".into(),
        };
        let editor = Caller::Ide {
            machine_id: "m".into(),
        };
        let model = Caller::Agent {
            agent: agent.clone(),
            root: agent,
            yolo: true,
        };
        let wakes = |query: Query| [&person, &editor, &model].map(|caller| query.wakes(caller));
        for query in [Query::Status, Query::Clis, Query::Resume] {
            assert_eq!(wakes(query), [true, false, false]);
        }
        assert_eq!(wakes(Query::Agents), [false, false, true]);
    }

    /// A name alone that misses because a machine runs a newer build reaches the client with that
    /// machine in `machines`, so the command line says why, as `facade list` does.
    #[test]
    fn a_name_not_found_keeps_the_unsearched_machines_on_the_wire() {
        let newer = MachineQueryResult {
            machine_id: "eu-id".into(),
            short_id: "eu".into(),
            name: "ssh-eu".into(),
            selector: "ssh-eu".into(),
            build: None,
            state: MachineState::Unreachable,
            status: MachineQueryStatus::Unavailable,
            last_seen: None,
            ssh_error: None,
            error: Some(
                "Facade Framework on sshlab@eu is newer than local build 0.0.2. Upgrade local \
                 Facade Framework and retry."
                    .into(),
            ),
        };
        let not_found = ErrorBody::new(Reason::NotFound, "no agent \"mix-eu\" was found");
        let wire = api::project_error(name_unsearched(not_found, "mix-eu", &[newer]));
        assert_eq!(wire.data.reason, "not_found");
        let machines = &wire.data.details.as_ref().expect("details")["machines"];
        assert_eq!(machines[0]["name"], "ssh-eu");
        assert_eq!(machines[0]["state"], "unreachable");
        assert!(
            machines[0]["error"]
                .as_str()
                .is_some_and(|error| error.contains("is newer than local build")),
            "{machines}"
        );
    }
}
