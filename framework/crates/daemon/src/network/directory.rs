//! Resolves targets in the caller's machine view and forwards only exact references.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use facade_base::address::{AgentAddress, AgentKey, parse_agent_address, parse_machine_selector};
use facade_base::api_v1::daemon::Caller;
use facade_base::api_v1::{self, Operation, daemon as wire};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::machine::MachineQueryResult;
use facade_base::model::machine::MachineState;
use facade_base::{
    model::agent::AgentRef,
    model::machine::{ExecutionOutcome, MachineIdentity, MachineQueryStatus, Unavailable},
};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::access::server::{Watch, WatchChange, WhenFull};
use crate::network::connections::{
    QueryRoute, RequestFailure, START_RECEIPT_WAIT, TargetReply, TargetRequest,
};
use crate::network::lookup::{self, LookupCandidate, OperationTarget, Reach};
use crate::network::machines::{offline_machine, project_machine_query};
use crate::records::api;
use crate::records::api::decode_value;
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
    /// ([`crate::network::connections::Network::wake_installed_route`]): a query never installs. Only what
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

#[derive(Default)]
pub(crate) struct QueriedAgents {
    pub(crate) agents: Vec<LookupCandidate>,
    pub(crate) machines: Vec<MachineQueryResult>,
    remote_session_names: SessionNames,
}

impl QueriedAgents {
    fn add_peer_records(
        &mut self,
        holder: &str,
        records: Vec<wire::AgentLookupCandidate>,
        active: bool,
    ) {
        for record in records
            .into_iter()
            .filter(|record| record.agent.reference.machine_id == holder)
        {
            // A released peer may send the session name only on the outer record (DAPI-17).
            if active && let Some(name) = record.session_name {
                self.remote_session_names
                    .insert(record.agent.reference.clone(), name);
            }
            let renews = crate::records::catalog::renews_unsaved_session(Some(&record.agent.cli));
            self.agents.push(LookupCandidate {
                info: record.agent,
                has_rule: record.has_rule,
                renews,
                stop_pending: record.stop_pending,
            });
        }
    }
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
            lookup::lookup(key, &reach, operation, rows)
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
                lookup::lookup_matches(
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
                    "The selected machine is no longer connected",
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
        let mut candidates = machine.map_or_else(
            || self.network.query_machines(),
            |id| BTreeMap::from([(id.to_owned(), QueryRoute::Current)]),
        );
        candidates.remove(&self.machine_id);
        let mut jobs = JoinSet::new();
        for id in candidates.keys().cloned() {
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
        // NET-4. A query across machines may discover a broken hop while opening its first session.
        candidates.retain(|id, route| {
            let retired =
                *route == QueryRoute::Remembered && self.network.remembered_query_retired(id);
            if retired {
                probes.remove(id);
            }
            !retired
        });
        let late: Vec<_> = candidates
            .into_keys()
            .filter(|id| !probes.contains_key(id))
            .collect();
        for id in &late {
            probes.insert(
                id.clone(),
                Err(ErrorBody::new(
                    Reason::Unavailable,
                    "The machine did not respond before the request deadline",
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
                            Some("The machine disconnected before it could be queried".into());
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
        let mut addresses = self.agent_addresses()?;
        let mut jobs = JoinSet::new();
        let base = Instant::now() + LIST_DEADLINE;
        let deadline = until.map_or(base, |until| base.min(until));
        let mut queried = QueriedAgents::default();
        let mut machines = BTreeMap::new();
        for mut result in rows {
            if result.machine_id == self.machine_id {
                result.status = MachineQueryStatus::Answered;
                let reach = if active {
                    Reach::from(caller)
                } else {
                    // The selector checks reach and reports refusals without target details.
                    Reach::All
                };
                queried.agents =
                    self.lookup_candidates(self.agents().iter(), &reach, active, &mut addresses)?;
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
        while let Some(task) = jobs.join_next().await {
            let (id, reply) = task.map_err(ErrorBody::internal)?;
            let row = machines.get_mut(&id).expect("each active query has a row");
            match reply {
                Ok((value, received_at)) => match observe_agent_reply(row, value, received_at) {
                    Ok(records) => queried.add_peer_records(&id, records, active),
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
        for candidate in &mut queried.agents {
            let agent = &mut candidate.info;
            if agent.reference.machine_id != self.machine_id {
                agent.address =
                    addresses.address(&agent.reference.machine_id, &agent.reference.agent_id)?;
            }
        }
        queried.machines = machines.into_values().collect();
        Ok(queried)
    }

    pub(crate) fn local_agent_records(
        &self,
        caller: &Caller,
        active: bool,
    ) -> Result<Vec<wire::AgentLookupCandidate>, ErrorBody> {
        let candidates = self.lookup_candidates(
            self.agents().iter(),
            &Reach::from(caller),
            active,
            &mut self.agent_addresses()?,
        )?;
        Ok(candidates
            .into_iter()
            .map(|candidate| wire::AgentLookupCandidate {
                // Released peers read this field in active rosters (DAPI-17).
                session_name: if active {
                    candidate.info.session_name.clone()
                } else {
                    None
                },
                agent: candidate.info,
                has_rule: candidate.has_rule,
                stop_pending: candidate.stop_pending,
            })
            .collect())
    }

    pub(crate) async fn list_scoped_agents(
        self: &Arc<Self>,
        caller: &Caller,
        scope: wire::Scope,
        until: Option<Instant>,
    ) -> Result<wire::AgentListResult, ErrorBody> {
        let mut records = if let wire::Scope::Machine { machine } = scope {
            let id = self.machine_for(Some(&machine))?;
            self.query_agents(caller, id.as_deref(), true, false)
                .await?
        } else {
            let wake = scope == wire::Scope::Reachable && Query::Agents.wakes(caller);
            self.query_scoped_agents(caller, scope, wake, until).await?
        };
        // DAPI-13: The IDE still uses the physical record to restore Pins.
        if !matches!(caller, Caller::Ide { .. }) {
            records.agents.retain(|candidate| !candidate.stop_pending);
        }
        Ok(agent_list_result(&self.machine_id, records))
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
        self.forward_call(
            target,
            caller,
            api::call::<O>(args),
            None,
            None,
            time_left.map(|left| Instant::now() + left),
        )
        .await
    }

    pub(crate) async fn forward_call(
        &self,
        target: &str,
        caller: &Caller,
        call: api_v1::CallParams,
        from_name: Option<String>,
        start_result: Option<wire::MessageRef>,
        deadline: Option<Instant>,
    ) -> Result<Value, ErrorBody> {
        let request = wire::ForwardParams {
            route: Vec::new(),
            caller: caller.clone(),
            request: wire::ForwardRequest::Call(call),
            time_left_ms: None,
            from_name,
            start_result,
        };
        self.call_peer(target, request, deadline).await
    }

    pub(crate) async fn forward_start_receipt(
        &self,
        target: &str,
        caller: &Caller,
        call: api_v1::CallParams,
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
            "The original start result is unknown. Check the destination's agent list before starting another agent.",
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
        self.call_peer_reporting(target, request, deadline, None)
            .await
    }

    pub(crate) async fn call_peer_reporting(
        &self,
        target: &str,
        request: wire::ForwardParams,
        deadline: Option<tokio::time::Instant>,
        progress: Option<crate::access::calls::CallProgress>,
    ) -> Result<Value, ErrorBody> {
        facade_base::perf_mark!("c6.request.sent", target);
        let answer = self
            .network
            .call_reporting(target, request, deadline, progress)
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
            arrived,
            deadline,
            cancelled,
            progress,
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
                let viewer = crate::access::server::next_viewer();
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
                                    Err(api::error("unavailable", "The subscription fell behind"))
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
                            Some(crate::access::calls::Forwarded {
                                from_name: forward.from_name,
                                start_result: forward.start_result,
                                remaining: forward.time_left_ms.map(Duration::from_millis),
                                arrived,
                                deadline,
                            }),
                            crate::access::server::CallStatus {
                                send_arrived: None,
                                progress,
                            },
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
    local_machine: &str,
    QueriedAgents {
        agents,
        machines,
        mut remote_session_names,
    }: QueriedAgents,
) -> wire::AgentListResult {
    let mut agents: Vec<_> = agents
        .into_iter()
        .map(|agent| {
            let mut info = agent.info;
            let session_name = if info.reference.machine_id == local_machine {
                info.session_name.take()
            } else {
                remote_session_names.remove(&info.reference)
            };
            lookup::list_row_with_session(info, session_name)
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
        .map(|machine| facade_base::texts::Unsearched {
            name: &machine.name,
            sleeping: machine.state == MachineState::Sleeping,
            error: machine.error.as_deref().or(machine.ssh_error.as_deref()),
        })
        .collect();
    if let Some(sentence) = facade_base::texts::unsearched_machines(input, &unsearched) {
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
            "Could not complete the lookup on {}",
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
    let records = decode_value(value);
    row.status = if records.is_ok() {
        MachineQueryStatus::Answered
    } else {
        MachineQueryStatus::Error
    };
    records
}

pub(crate) fn machine_selector(
    text: &str,
) -> Result<facade_base::address::MachineSelector<'_>, ErrorBody> {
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
            "Only a person can change machine connections",
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::Path;
    use std::sync::atomic::Ordering;
    use std::time::UNIX_EPOCH;

    use serde_json::json;

    use crate::control::resume::ResumeFilter;
    use crate::network::connections::Network;
    use crate::records::agents::AgentHandle;
    use crate::records::store::Store;
    use facade_base::test_support::TestFolder;
    use facade_kernel::runtime::test_support::unconnected;

    const HOLDER: &str = "e0dc2812-46d1-4cf2-82d2-e4940b1ef844";

    pub(crate) fn holder_with_records(folder: &Path, count: usize) -> Arc<Daemon> {
        let store = Store::in_memory();
        let network = Network::new(
            wire::ConnectedMachine {
                machine_id: HOLDER.into(),
                boot_id: facade_base::system::random_uuid(),
                name: "holder".into(),
                build: facade_base::build::id(),
                ssh_cleans_processes: None,
            },
            None,
            mpsc::unbounded_channel().0,
        );
        // Hold a fixture file for the run registry. No processes or background tasks are started.
        let program = folder.join("bin").join("test-build").join("facade");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, []).unwrap();
        let held =
            Arc::new(facade_base::test_support::hold_programs(&program, "test-build").unwrap());
        let framework = folder.join("framework");
        std::fs::create_dir_all(&framework).unwrap();
        let connected = unconnected(folder, held);
        let (daemon, _recovery) = Daemon::new(
            &framework,
            store,
            HOLDER.into(),
            network,
            connected,
            |_, _, _, _| unreachable!("no test removes a machine"),
        );
        let daemon = Arc::new(daemon);
        for number in 1..=count {
            let id = format!("a{number}");
            let name = format!("Worker {number}");
            let session = format!("test-session-{number}");
            let mut saved = crate::records::store::tests::record(&id);
            saved.name.clone_from(&name);
            saved.session = Some(session.clone());
            if number == count {
                saved.created_at = "2026-11-13T00:00:00.000Z".into();
            }
            daemon.store.insert(&saved).unwrap();
            if number % 2 == 1 {
                daemon
                    .store
                    .record_session_name(
                        &id,
                        &session,
                        Some(&format!("Conversation {number}")),
                        false,
                    )
                    .unwrap();
            }
            let mut info = lookup::tests::agent(&id, &name, None, &id, false);
            info.cli = "claude".into();
            info.session = Some(session);
            info.created_at = saved.created_at;
            let handle = AgentHandle::for_record(info, "claude".into());
            daemon.agents.lock().unwrap().insert(id, handle);
        }
        daemon
    }

    /// DAPI-11, DAPI-13, DAPI-17, DAPI-22. Count the actual SQLite statements and acquisitions of
    /// the store connection mutex inside the projection, after the machine scope is resolved.
    #[tokio::test]
    async fn record_projections_use_one_launch_snapshot_for_every_nonempty_batch() {
        let person = Caller::Terminal {
            machine_id: HOLDER.into(),
        };
        for count in [0, 1, 500] {
            let folder = TestFolder::new(&format!("launch-projection-{count}"));
            let daemon = holder_with_records(&folder, count);
            let selects = daemon.store.count_selects();
            let reads = || {
                (
                    selects.load(Ordering::Relaxed),
                    daemon.store.connection_locks(),
                )
            };
            let assert_reads = |label, before: (usize, usize)| {
                let after = reads();
                let actual = (after.0 - before.0, after.1 - before.1);
                let expected = usize::from(count != 0);
                eprintln!(
                    "{label} N={count}: {} SELECTs, {} connection locks",
                    actual.0, actual.1
                );
                assert_eq!(actual, (expected, expected), "{label} for {count} agents");
            };
            let local_scope = || {
                vec![machine_query_result(
                    daemon.network.machines().into_iter().next().unwrap(),
                    MachineQueryStatus::Unavailable,
                )]
            };

            let before = reads();
            let roster = daemon
                .read_agent_records(&person, local_scope(), true, false, None)
                .await
                .unwrap();
            let list = agent_list_result(HOLDER, roster).agents;
            assert_reads("local roster", before);
            assert_eq!(list.len(), count);
            if count > 0 {
                assert_eq!(list[0].reference.agent_id, format!("a{count}"));
            }
            if count > 1 {
                assert_eq!(list[1].reference.agent_id, "a1");
            }
            for agent in list {
                let number: usize = agent.reference.agent_id[1..].parse().unwrap();
                let name = (number % 2 == 1).then(|| format!("Conversation {number}"));
                assert_eq!(agent.session_name, name);
            }

            let before = reads();
            let lookup = daemon
                .read_agent_records(&person, local_scope(), false, false, None)
                .await
                .unwrap();
            assert_reads("local lookup records", before);
            assert_eq!(lookup.agents.len(), count);
            if count > 0 {
                let found = lookup::lookup(
                    AgentKey::Name("Worker 1"),
                    &Reach::All,
                    OperationTarget::Inspect,
                    &lookup.agents,
                )
                .unwrap();
                assert_eq!(found.agent_id, "a1");
            }
            if count > 1 {
                let caller = Caller::Agent {
                    agent: wire::AgentRef {
                        machine_id: HOLDER.into(),
                        agent_id: "a1".into(),
                    },
                    root: wire::AgentRef {
                        machine_id: HOLDER.into(),
                        agent_id: "a1".into(),
                    },
                    yolo: false,
                };
                let filtered = daemon
                    .read_agent_records(&caller, local_scope(), true, false, None)
                    .await
                    .unwrap();
                assert_eq!(filtered.agents.len(), 1);
                assert_eq!(filtered.agents[0].info.reference.agent_id, "a1");
                let for_lookup = daemon
                    .read_agent_records(&caller, local_scope(), false, false, None)
                    .await
                    .unwrap();
                let error = lookup::lookup(
                    AgentKey::Name("Worker 2"),
                    &Reach::from(&caller),
                    OperationTarget::Inspect,
                    &for_lookup.agents,
                )
                .unwrap_err();
                assert_eq!(error.data.reason, Reason::Refused);
            }

            let before = reads();
            let peer = daemon.local_agent_records(&person, true).unwrap();
            assert_reads("peer roster", before);
            assert_eq!(peer.len(), count);
            for record in peer {
                assert_eq!(record.session_name, record.agent.session_name);
            }

            for agent in daemon.agents() {
                agent.mark_ended();
            }
            let before = reads();
            let resumed = daemon
                .local_resume_candidates(
                    &ResumeFilter {
                        all: true,
                        folder: None,
                    },
                    false,
                    false,
                )
                .await
                .unwrap();
            assert_reads("local resume records", before);
            assert_eq!(resumed.len(), count);
            for record in resumed.into_iter().map(|record| record.into_wire()) {
                let reference = record.agent.unwrap();
                let number: usize = reference.agent_id[1..].parse().unwrap();
                let name = (number % 2 == 1).then(|| format!("Conversation {number}"));
                assert_eq!(record.session_name, name);
            }
        }
    }

    /// DAPI-17. The active roster accepts a v1 peer that only knows the outer session name field.
    #[test]
    fn a_roster_accepts_a_released_peers_outer_session_name() {
        let folder = TestFolder::new("older-peer-session-name");
        let daemon = holder_with_records(&folder, 1);
        let caller = Caller::Terminal {
            machine_id: HOLDER.into(),
        };
        let records = daemon.local_agent_records(&caller, true).unwrap();
        let mut reply = serde_json::to_value(records).unwrap();
        let record = &mut reply[0];
        assert_eq!(record["session_name"], "Conversation 1");
        let agent = record["agent"].as_object_mut().unwrap();
        agent.remove("session_name");
        agent.get_mut("reference").unwrap()["machine_id"] = json!("older");
        let mut queried = QueriedAgents::default();
        queried.add_peer_records("older", decode_value(reply).unwrap(), true);
        let rows = agent_list_result(HOLDER, queried).agents;
        assert_eq!(rows[0].reference.machine_id, "older");
        assert_eq!(rows[0].session_name.as_deref(), Some("Conversation 1"));
    }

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
        let not_found = || ErrorBody::new(Reason::NotFound, "No agent \"Later\" was found");
        let awake = [row("devbox", MachineState::Online)];
        let error = name_unsearched(not_found(), "Later", &awake);
        assert_eq!(error.message, "No agent \"Later\" was found");
        assert!(error.data.machines.is_empty());

        let one = [
            row("devbox", MachineState::Online),
            row("ssh-us", MachineState::Sleeping),
        ];
        let error = name_unsearched(not_found(), "Later", &one);
        assert_eq!(
            error.message,
            "No agent \"Later\" was found. ssh-us is sleeping and was not searched; use \
             Later@ssh-us to target it, or run 'facade resume' to list resumable agents and \
             sessions there"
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
                "ssh-us, ssh-eu and ssh-asia are sleeping and were not searched; use a \
                 machine-qualified address, e.g. Later@ssh-us, or run 'facade resume' to list \
                 resumable agents and sessions there"
            ),
            "{}",
            error.message
        );

        let mut relayed = row("ssh-us", MachineState::Unreachable);
        relayed.error = Some("Could not reach laptop: it is not connected.".into());
        let error = name_unsearched(not_found(), "us-pi", &[relayed]);
        assert_eq!(
            error.message,
            "No agent \"Later\" was found. ssh-us could not be searched: Could not reach \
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

        let refused = ErrorBody::new(Reason::Refused, "That agent is outside your creation tree");
        let error = name_unsearched(refused, "Later", &one);
        assert_eq!(error.message, "That agent is outside your creation tree");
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
                "Facade Framework on tester@eu is newer than local build 0.0.2. Upgrade local \
                 Facade Framework and retry."
                    .into(),
            ),
        };
        let not_found = ErrorBody::new(Reason::NotFound, "No agent \"mix-eu\" was found");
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
