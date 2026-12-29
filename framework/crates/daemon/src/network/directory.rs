//! Resolves targets in the caller's machine view and forwards only exact references.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, SystemTime};

use facade_base::address::{AgentAddress, AgentKey, parse_agent_address};
use facade_base::api_v1::daemon::Caller;
use facade_base::api_v1::{self, Operation, daemon as wire, from_json};
use facade_base::model::agent::{
    AgentKind, AgentLabel, AgentState, CreatorKind, ManagedAgent, ManagedAgentState,
};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::machine::MachineQueryResult;
use facade_base::model::machine::MachineState;
use facade_base::model::message::Sender;
use facade_base::process::ProcessState;
use facade_base::ssh::RemoteStart;
use facade_base::{
    model::agent::AgentRef,
    model::machine::{ExecutionOutcome, MachineIdentity, MachineQueryStatus, Unavailable},
};
use serde_json::Value;
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::errors::received_error;
use crate::network::Network;
use crate::network::connections::QueryRoute;
use crate::network::lookup::{self, LookupCandidate, OperationTarget, Reach};
use crate::network::machines::{
    AgentAddresses, machine_query_failure, machine_query_result, machine_selector, offline_machine,
    project_machine_query,
};
use crate::network::session::{
    CallProgress, RequestFailure, START_RECEIPT_WAIT, Subscription, WatchObserver,
};
use crate::records::{AgentHandle, CreationSource, LaunchDetails};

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
    /// ([`RemoteStart::WakeOnly`]): a query never installs. Only what makes an agent run on a
    /// machine, a start there or a resume onto it over the direct connection, may install
    /// ([`Network::open_route`]). A person's status, CLI listing and resume wake the machines, and
    /// so does a model's list of every machine's agents, which also shows what each can start. A
    /// person's or an editor's list of running agents leaves sleeping machines asleep, since they
    /// run none, as do the editor's other queries. A query that names one machine wakes it this way
    /// for any caller.
    pub(crate) fn wakes(self, caller: &Caller) -> bool {
        match self {
            Self::Status | Self::Clis | Self::Resume => matches!(caller, Caller::Terminal { .. }),
            Self::Agents => matches!(caller, Caller::Agent { .. }),
        }
    }
}

#[derive(Default)]
pub(crate) struct QueriedAgents {
    pub(crate) agents: Vec<LookupCandidate>,
    pub(crate) machines: Vec<MachineQueryResult>,
}

impl QueriedAgents {
    fn add_peer_records(&mut self, holder: &str, records: Vec<wire::AgentLookupCandidate>) {
        for record in records
            .into_iter()
            .filter(|record| record.agent.reference.machine_id == holder)
        {
            let renews = crate::records::renews_unsaved_session(Some(&record.agent.cli));
            self.agents.push(LookupCandidate {
                info: record.agent,
                has_rule: record.has_rule,
                renews,
                stop_pending: record.stop_pending,
            });
        }
    }
}

/// The committed launch details and machine selectors for one projection (LIFE-2, DAPI-17).
pub(crate) struct AgentProjection<'a> {
    network: &'a Network,
    launches: HashMap<String, LaunchDetails>,
    addresses: &'a mut AgentAddresses,
}

impl AgentProjection<'_> {
    pub(crate) fn take_launch(&mut self, info: &ManagedAgent) -> LaunchDetails {
        if info.machine_id == self.network.records.machine_id() {
            self.launches.remove(&info.agent_id).unwrap_or_default()
        } else {
            LaunchDetails::default()
        }
    }

    pub(crate) fn agent(&mut self, info: ManagedAgent) -> Result<wire::AgentInfo, ErrorBody> {
        let fields = self.take_launch(&info);
        self.agent_with_launch(info, fields)
    }

    pub(crate) fn agent_with_launch(
        &mut self,
        info: ManagedAgent,
        fields: LaunchDetails,
    ) -> Result<wire::AgentInfo, ErrorBody> {
        let address = self.addresses.address(&info.machine_id, &info.agent_id)?;
        Ok(self.network.agent_view(info, fields, address))
    }
}

impl Network {
    pub(crate) async fn addressed_agent(
        &self,
        caller: &Caller,
        target: wire::AgentTarget,
        operation: OperationTarget,
    ) -> Result<AgentRef, ErrorBody> {
        let input = match target {
            wire::AgentTarget::Reference(reference) => return Ok(reference.into()),
            wire::AgentTarget::Selector(agent) => agent,
        };
        let parsed = parse_agent_address(&input)
            .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
        let reach = Reach::from(caller);
        let resolve = |key: AgentKey<'_>, rows: &[LookupCandidate]| {
            lookup::lookup(&input, key, &reach, operation, rows)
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
                    .query_agents(caller, &target.machine_id, false)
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
                // A match from the first search lets us ignore missing replies only if the named
                // machine also answers the search for the literal name (NET-27).
                let named_match = selected.iter().any(|candidate| candidate.matches(agent))
                    && machines.iter().any(|machine| {
                        machine.machine_id == target.machine_id
                            && machine.status == MachineQueryStatus::Answered
                    });
                if !named_match
                    && let Some(error) = unanswered_lookup(&machines)
                    && resolve(literal, &rows)
                        .is_err_and(|error| error.data.reason == Reason::NotFound)
                {
                    return Err(error);
                }
                lookup::lookup_matches(
                    &input,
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

    async fn reachable_lookup_records(&self, caller: &Caller) -> Result<QueriedAgents, ErrorBody> {
        let rows = self.query_machine_states(None, caller, false, None).await?;
        self.read_agent_records(caller, rows, false, false, None)
            .await
    }

    /// Returns the agent records for `machine`. If the machine is remote, wakes its daemon first
    /// using the build installed there.
    pub(crate) async fn query_agents(
        &self,
        caller: &Caller,
        machine: &str,
        active: bool,
    ) -> Result<QueriedAgents, ErrorBody> {
        if machine != self.records.machine_id() {
            self.open_route(machine, caller, RemoteStart::WakeOnly)
                .await?;
        }
        let rows: Vec<_> = self
            .public_machines()?
            .into_iter()
            .filter(|row| row.machine_id == machine)
            .map(|row| machine_query_result(row, MachineQueryStatus::Unavailable))
            .collect();
        if rows.is_empty() {
            return Err(self.machine_failure(
                machine,
                ErrorBody::new(
                    Reason::Unavailable,
                    "The selected machine is no longer connected",
                ),
            ));
        }
        self.read_agent_records(caller, rows, active, true, None)
            .await
    }

    /// A scope query can wait for saved routes. Only `wake` wakes the sleeping ones. With `until`,
    /// it answers by then with the machines that answered and names the others.
    pub(crate) async fn query_scoped_agents(
        &self,
        caller: &Caller,
        scope: wire::Scope,
        wake: bool,
        until: Option<Instant>,
    ) -> Result<QueriedAgents, ErrorBody> {
        let machine = match scope {
            wire::Scope::Reachable => None,
            wire::Scope::Local => Some(self.records.machine_id().to_owned()),
            wire::Scope::Machine { machine } => self.machine_for(Some(&machine))?,
        };
        if machine.as_deref() == Some(self.records.machine_id()) {
            return self
                .query_agents(caller, self.records.machine_id(), true)
                .await;
        }
        // Waking stops early enough to leave the answered machines time to send their records.
        let wake_until = until.map(|until| until.checked_sub(RECORDS_TIME).unwrap_or(until));
        let rows = self
            .query_machine_states(machine.as_deref(), caller, wake, wake_until)
            .await?;
        self.read_agent_records(caller, rows, true, false, until)
            .await
    }

    /// Establishes the reachable routes and records each attempt's result. With `wake`, each
    /// sleeping machine wakes as a query wakes it ([`Query::wakes`]).
    ///
    /// With `until`, a machine whose attempt has not finished by then is reported as not answering
    /// in time, and the others are returned.
    pub(crate) async fn query_machine_states(
        &self,
        machine: Option<&str>,
        caller: &Caller,
        wake: bool,
        until: Option<Instant>,
    ) -> Result<Vec<MachineQueryResult>, ErrorBody> {
        let mut candidates = machine.map_or_else(
            || self.connections.query_machines(),
            |id| BTreeMap::from([(id.to_owned(), QueryRoute::Current)]),
        );
        candidates.remove(self.records.machine_id());
        let start = if wake {
            RemoteStart::WakeOnly
        } else {
            RemoteStart::ConnectOnly
        };
        let mut jobs = JoinSet::new();
        for id in candidates.keys().cloned() {
            let connections = self.connections.clone();
            let caller = caller.clone();
            jobs.spawn(async move {
                let result = connections.open_route(&id, &caller, start).await;
                (id, result.map_err(received_error))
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
                *route == QueryRoute::Remembered && self.connections.remembered_query_retired(id);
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
                && (row.machine_id == self.records.machine_id()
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
                name: self.connections.kept_name(id).unwrap_or_else(|| id.clone()),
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
        &self,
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
            if result.machine_id == self.records.machine_id() {
                result.status = MachineQueryStatus::Answered;
                let reach = if active {
                    Reach::from(caller)
                } else {
                    // The selector checks reach and reports refusals without target details.
                    Reach::All
                };
                queried.agents = self.lookup_candidates(
                    self.records.agents().iter(),
                    &reach,
                    active,
                    &mut addresses,
                )?;
            } else if result.state == MachineState::Online || strict {
                let connections = self.connections.clone();
                let id = result.machine_id.clone();
                let args = wire::InternalAgentRecordsArgs { active };
                let request = wire::ForwardParams::call(
                    caller,
                    api_v1::CallParams::of::<wire::InternalAgentRecords>(args),
                    None,
                );
                jobs.spawn(async move {
                    let result = connections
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
                    Ok(records) => queried.add_peer_records(&id, records),
                    Err(error) if strict => return Err(self.machine_failure(&id, error)),
                    Err(error) => row.error = Some(error.message),
                },
                Err(error) if strict => {
                    return Err(self.machine_failure(&id, received_error(error.into())));
                }
                Err(error) => {
                    row.status = match &error {
                        RequestFailure::TimedOut(_) => MachineQueryStatus::TimedOut,
                        RequestFailure::Unreachable(_) => MachineQueryStatus::Unavailable,
                        RequestFailure::Failed(_) => MachineQueryStatus::Error,
                    };
                    let error: facade_base::api_v1::ErrorBody = error.into();
                    row.error = Some(error.message);
                }
            }
        }
        for candidate in &mut queried.agents {
            let agent = &mut candidate.info;
            if agent.reference.machine_id != self.records.machine_id() {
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
            self.records.agents().iter(),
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
        &self,
        caller: &Caller,
        scope: wire::Scope,
        until: Option<Instant>,
    ) -> Result<wire::AgentListResult, ErrorBody> {
        let mut records = if let wire::Scope::Machine { machine } = scope {
            let machine = self.select_machine(machine_selector(&machine)?)?;
            self.query_agents(caller, &machine.machine_id, true).await?
        } else {
            let wake = scope == wire::Scope::Reachable && Query::Agents.wakes(caller);
            self.query_scoped_agents(caller, scope, wake, until).await?
        };
        // DAPI-13: The IDE still uses the physical record to restore Pins.
        if !matches!(caller, Caller::Ide { .. }) {
            records.agents.retain(|candidate| !candidate.stop_pending);
        }
        Ok(agent_list_result(records))
    }

    pub(crate) fn machine_for(&self, selector: Option<&str>) -> Result<Option<String>, ErrorBody> {
        selector
            .map(|selector| {
                self.select_machine(machine_selector(selector)?)
                    .map(|row| row.machine_id)
            })
            .transpose()
    }

    /// Calls `O` on `target` on behalf of `caller`. Returns the successful reply as a JSON value,
    /// preserving fields this build does not recognize.
    pub(crate) async fn call<O: Operation>(
        &self,
        target: &str,
        caller: &Caller,
        args: O::Args,
        time_left: Option<Duration>,
    ) -> Result<Value, ErrorBody> {
        let request = wire::ForwardParams::call(caller, api_v1::CallParams::of::<O>(args), None);
        let deadline = time_left.map(|left| Instant::now() + left);
        self.forward(target, request, deadline, None).await
    }

    /// Forwards `request` to `target` and returns the reply. If supplied, `progress` reports when a
    /// start is queued for a slot or which stops were accepted.
    pub(crate) async fn forward(
        &self,
        target: &str,
        request: wire::ForwardParams,
        deadline: Option<Instant>,
        progress: Option<CallProgress>,
    ) -> Result<Value, ErrorBody> {
        facade_base::perf_mark!("c6.request.sent", target);
        let answer = self
            .connections
            .call_reporting(target, request, deadline, progress)
            .await;
        facade_base::perf_mark!("c6.request.answer", target);
        answer
            .map(|(value, _)| value)
            .map_err(|failure| self.remote_error(target, failure.into()))
    }

    /// Watches the topic specified by `request` on `target`. If supplied, `observe` sees each
    /// change before it reaches the subscription.
    pub(crate) async fn watch(
        &self,
        target: &str,
        request: wire::ForwardParams,
        deadline: Option<Instant>,
        observe: Option<WatchObserver>,
    ) -> Result<Subscription, ErrorBody> {
        self.connections
            .watch_with_observer(target, request, deadline, observe)
            .await
            .map_err(|failure| self.remote_error(target, failure.into()))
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
            self.open_route(target, caller, RemoteStart::WakeOnly)
                .await?;
            let request = wire::ForwardParams {
                time_left_ms: Some(0),
                ..wire::ForwardParams::call(caller, call, None)
            };
            self.forward(target, request, Some(deadline), None).await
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
            matches: Vec::new(),
            unanswered: Vec::new(),
        });
        Err(self.machine_failure(target, error))
    }

    pub(crate) fn local_target(
        &self,
        caller: &Caller,
        reference: &AgentRef,
        operation: OperationTarget,
    ) -> Result<AgentHandle, ErrorBody> {
        let Some(agent) = self.records.agent(&reference.agent_id) else {
            let address = self.agent_address(reference)?;
            let mut error = lookup::no_agent(&address);
            if !matches!(caller, Caller::Agent { .. }) {
                error.data.record_removal = self
                    .records
                    .agent_table()
                    .removal_cause(&reference.agent_id)
                    .map_err(ErrorBody::internal)?
                    .map(|cause| match cause {
                        crate::records::RemovalCause::Expired => {
                            facade_base::model::error::AgentRemoval::Expired
                        }
                        crate::records::RemovalCause::Removed => {
                            facade_base::model::error::AgentRemoval::Removed
                        }
                    });
            }
            return Err(error);
        };
        let info = agent.info();
        let reach = Reach::from(caller);
        if !reach.reaches(&info) {
            return Err(Reach::refusal(&reference.agent_id));
        }
        lookup::lookup(
            &reference.agent_id,
            AgentKey::Number(&reference.agent_id),
            &reach,
            operation,
            &[self.lookup_candidate(&agent)?],
        )?;
        Ok(agent)
    }

    fn lookup_candidate(&self, agent: &AgentHandle) -> Result<LookupCandidate, ErrorBody> {
        let (info, stop_pending) = agent.stop_projection();
        Ok(LookupCandidate {
            info: self.public_agent(info)?,
            has_rule: agent.rule().is_some(),
            renews: crate::records::renews_unsaved_session(agent.rule()),
            stop_pending,
        })
    }

    pub(crate) fn lookup_candidates<'a>(
        &self,
        agents: impl IntoIterator<Item = &'a AgentHandle>,
        reach: &Reach,
        active: bool,
        addresses: &mut AgentAddresses,
    ) -> Result<Vec<LookupCandidate>, ErrorBody> {
        let agents: Vec<_> = agents
            .into_iter()
            .filter_map(|agent| {
                let (info, stop_pending) = agent.stop_projection();
                (reach.reaches(&info) && (!active || info.process == ProcessState::Running)).then(
                    || {
                        let renews = crate::records::renews_unsaved_session(agent.rule());
                        (info, agent.rule().is_some(), renews, stop_pending)
                    },
                )
            })
            .collect();
        let mut projection =
            self.agent_projection(agents.iter().map(|(info, ..)| info), addresses)?;
        agents
            .into_iter()
            .map(|(info, has_rule, renews, stop_pending)| {
                Ok(LookupCandidate {
                    info: projection.agent(info)?,
                    has_rule,
                    renews,
                    stop_pending,
                })
            })
            .collect()
    }

    pub(crate) fn agent_projection<'a, 'info>(
        &'a self,
        agents: impl IntoIterator<Item = &'info ManagedAgent>,
        addresses: &'a mut AgentAddresses,
    ) -> Result<AgentProjection<'a>, ErrorBody> {
        let ids: Vec<_> = agents
            .into_iter()
            .filter(|info| info.machine_id == self.records.machine_id())
            .map(|info| info.agent_id.as_str())
            .collect();
        let launches = self
            .records
            .agent_table()
            .launch_details_for(&ids)
            .map_err(ErrorBody::internal)?;
        Ok(AgentProjection {
            network: self,
            launches,
            addresses,
        })
    }

    pub(crate) fn public_agent(&self, info: ManagedAgent) -> Result<wire::AgentInfo, ErrorBody> {
        let fields = if info.machine_id == self.records.machine_id() {
            self.records
                .agent_table()
                .launch_details(&info.agent_id)
                .map_err(ErrorBody::internal)?
        } else {
            LaunchDetails::default()
        };
        let address = self.agent_address(&info.reference())?;
        Ok(self.agent_view(info, fields, address))
    }

    fn agent_view(
        &self,
        info: ManagedAgent,
        fields: LaunchDetails,
        address: String,
    ) -> wire::AgentInfo {
        let options = fields.options.unwrap_or_default();
        let title = (info.machine_id == self.records.machine_id())
            .then(|| self.records.agent(&info.agent_id))
            .flatten()
            .and_then(|agent| agent.title());
        let (kind, state) = if info.guest {
            (AgentKind::Guest, AgentState::Online)
        } else {
            (AgentKind::Managed, public_state(info.state))
        };
        let creator_kind = fields
            .source
            .or_else(|| info.creator.as_ref().map(|_| CreationSource::Agent))
            .map(|source| match source {
                CreationSource::Agent => CreatorKind::Agent,
                CreationSource::CommandLine => CreatorKind::CommandLine,
                CreationSource::VsCode => CreatorKind::VsCode,
            });
        wire::AgentInfo {
            reference: (&info.reference()).into(),
            address,
            kind,
            state,
            creator_kind,
            title,
            args: options.args,
            model: options.model,
            effort: options.effort,
            started_at: fields.started_at.unwrap_or_else(|| info.created_at.clone()),
            label: None,
            unreachable: false,
            name: info.name,
            cli: info.cli,
            cwd: info.cwd,
            pid: info.pid,
            process: info.process,
            size: info
                .cols
                .zip(info.rows)
                .map(|(cols, rows)| api_v1::Size { cols, rows }),
            created_at: info.created_at,
            creator: info.creator.map(|agent_id| wire::AgentRef {
                machine_id: info
                    .creator_machine_id
                    .unwrap_or_else(|| info.machine_id.clone()),
                agent_id,
            }),
            root: wire::AgentRef {
                machine_id: info.root_machine_id.unwrap_or(info.machine_id),
                agent_id: info.root,
            },
            yolo: info.yolo,
            exit: info.exit,
            session: info.session,
            state_detail: info.state_detail,
            said: info.said,
            tools_state: info.tools_state,
            tools_reason: info.tools_reason,
            session_name: fields.session_name,
        }
    }

    pub(crate) fn agent_label(&self, agent: &AgentHandle) -> Result<AgentLabel, ErrorBody> {
        let info = agent.info();
        let address = self.agent_address(&info.reference())?;
        Ok(agent_label_of(info, address, agent.rule().is_some()))
    }

    /// Refuses an operation on `agent`, which the caller may operate on: its name and address, then
    /// `why`, the rest of the sentence.
    pub(crate) fn agent_refusal(
        &self,
        agent: &AgentHandle,
        reason: Reason,
        why: &str,
    ) -> ErrorBody {
        let label = match self.agent_label(agent) {
            Ok(label) => label,
            Err(error) => return error,
        };
        let agent = lookup::display_agent(&label.name, &label.address);
        let mut error = ErrorBody::new(reason, format!("{agent} {why}"));
        error.data.agents.push(label);
        error
    }

    /// Adds evidence about an agent which the caller was already authorized to operate on.
    pub(crate) fn with_agent_error(&self, agent: &AgentHandle, mut error: ErrorBody) -> ErrorBody {
        if error.data.agents.is_empty()
            && let Ok(label) = self.agent_label(agent)
        {
            error.data.agents.push(label);
        }
        error
    }

    /// Converts addresses in `error` to their local forms. Uses `machine_id` to identify the
    /// affected machine if it was unreachable or SSH required user input.
    pub(crate) fn remote_error(&self, machine_id: &str, error: api_v1::ErrorBody) -> ErrorBody {
        let error = self.project_remote_error(received_error(error));
        if error.data.unavailable.is_some() || error.data.ssh_interaction.is_some() {
            self.machine_failure(machine_id, error)
        } else {
            error
        }
    }

    fn project_remote_error(&self, mut error: ErrorBody) -> ErrorBody {
        let data = &mut *error.data;
        let mut projected = std::collections::BTreeMap::new();
        for label in &mut data.agents {
            if let Ok(address) = self.agent_address(&label.reference) {
                let original = std::mem::replace(&mut label.address, address);
                if original != label.address {
                    error.message =
                        relabeled(&error.message, &label.name, &original, &label.address);
                }
                projected.insert(original, &label.address);
            }
        }
        for candidate in &mut data.candidates {
            if let Some(&address) = projected.get(candidate) {
                candidate.clone_from(address);
            }
        }
        if !data.machines.is_empty()
            && let Ok(visible) = self.machine_identities()
        {
            for row in &mut data.machines {
                project_machine_query(row, &visible);
            }
        }
        error
    }
}

/// Replaces the address `theirs` with `ours` in the label of agent `name`. A refusal has the label
/// at its start or names the agent that has a session open. The same text elsewhere in `message`,
/// such as in a path, stays unchanged.
fn relabeled(message: &str, name: &str, theirs: &str, ours: &str) -> String {
    if message == lookup::session_open_in(name, theirs) {
        return lookup::session_open_in(name, ours);
    }
    let [theirs, ours] = [theirs, ours].map(|address| lookup::display_agent(name, address));
    match message.strip_prefix(&theirs) {
        Some(why) => format!("{ours}{why}"),
        None => message.to_owned(),
    }
}

fn agent_list_result(queried: QueriedAgents) -> wire::AgentListResult {
    let mut agents: Vec<_> = (queried.agents.into_iter())
        .map(|agent| lookup::list_row(agent.info))
        .collect();
    agents.sort_by(|a, b| {
        b.started_at
            .cmp(&a.started_at)
            .then_with(|| a.reference.cmp(&b.reference))
    });
    wire::AgentListResult {
        agents,
        machines: (queried.machines.into_iter())
            .map(wire::MachineQuery::from)
            .collect(),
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
    let (sleeping, unreachable): (Vec<&MachineQueryResult>, Vec<_>) = skipped
        .iter()
        .partition(|machine| machine.state == MachineState::Sleeping);
    let sleeping: Vec<_> = sleeping.iter().map(|machine| &*machine.name).collect();
    let left_asleep = match sleeping[..] {
        [] => None,
        [machine] => Some(format!(
            "{machine} is sleeping and was not searched; use {input}@{machine} to target it"
        )),
        [first, .., last] => Some(format!(
            "{} and {last} are sleeping and were not searched; use a machine-qualified address, \
             e.g. {input}@{first}",
            sleeping[..sleeping.len() - 1].join(", ")
        )),
    };
    if let Some(left_asleep) = left_asleep {
        error.message += &format!(
            " {left_asleep}, or run 'facade resume' to list resumable agents and sessions there."
        );
    }
    for machine in unreachable {
        let reason = (machine.error.as_deref())
            .or(machine.ssh_error.as_deref())
            .unwrap_or("it could not be reached");
        let reason = reason.trim_end_matches('.');
        error.message += &format!(" {} could not be searched: {reason}.", machine.name);
    }
    error.data.machines = skipped.into_iter().cloned().collect();
    error
}

fn unanswered_lookup(machines: &[MachineQueryResult]) -> Option<ErrorBody> {
    let unanswered: Vec<_> = machines
        .iter()
        .filter(|machine| {
            machine.state == MachineState::Online && machine.status != MachineQueryStatus::Answered
        })
        .collect();
    if unanswered.is_empty() {
        return None;
    }
    let names: Vec<_> = unanswered.iter().map(|machine| &*machine.name).collect();
    let mut message = format!("Could not complete the lookup on {}.", names.join(", "));
    for reason in unanswered
        .iter()
        .filter_map(|machine| machine.error.as_deref())
    {
        message += &format!(" {}.", reason.trim_end_matches('.'));
    }
    let mut error = ErrorBody::new(Reason::Unavailable, message);
    error.data.unavailable = Some(facade_base::model::machine::Unavailable {
        execution: facade_base::model::machine::ExecutionOutcome::NotExecuted,
        machine: None,
        matches: Vec::new(),
        unanswered: unanswered
            .into_iter()
            .map(|machine| MachineIdentity {
                machine_id: machine.machine_id.clone(),
                name: machine.name.clone(),
            })
            .collect(),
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
    let records = from_json(value);
    row.status = if records.is_ok() {
        MachineQueryStatus::Answered
    } else {
        MachineQueryStatus::Error
    };
    records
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

pub(crate) fn agent_label_of(info: ManagedAgent, address: String, has_rule: bool) -> AgentLabel {
    AgentLabel {
        reference: info.reference(),
        address,
        name: info.name,
        cli: info.cli,
        state: if info.guest {
            AgentState::Online
        } else {
            public_state(info.state)
        },
        resumable: has_rule && info.session.is_some(),
    }
}

fn public_state(state: ManagedAgentState) -> AgentState {
    match state {
        ManagedAgentState::Starting => AgentState::Starting,
        ManagedAgentState::Working => AgentState::Working,
        ManagedAgentState::WaitingForYou => AgentState::WaitingForYou,
        ManagedAgentState::JustDone => AgentState::JustDone,
        ManagedAgentState::Idle => AgentState::Idle,
        ManagedAgentState::Error => AgentState::Error,
        ManagedAgentState::Ended => AgentState::Ended,
        ManagedAgentState::Unknown => AgentState::Unknown,
        _ => AgentState::Unrecognized,
    }
}

pub(crate) fn sender_from(caller: &Caller, from_name: Option<String>) -> Sender {
    match caller {
        Caller::Agent { agent, .. } => Sender {
            from: agent.agent_id.clone(),
            from_name,
        },
        _ => Sender {
            from: "command_line".into(),
            from_name: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::time::UNIX_EPOCH;

    use facade_base::api_v1::daemon::ConnectedMachine;
    use serde_json::json;
    use tokio::io::{BufReader, duplex, split};
    use tokio::sync::mpsc;

    use crate::errors::project_error;
    use crate::network::connections::Connections;
    use crate::network::session::{TargetReply, TargetRequest};
    use crate::network::wire::MachineGreeting;
    use crate::test_support::{MACHINE, agent, control_of, holder_with_records};
    use facade_base::test_support::TestFolder;

    /// Only the address in the agent's label changes. The same text in the agent's name or in a path
    /// stays unchanged.
    #[test]
    fn a_remote_refusal_changes_the_address_and_no_name() {
        for name in ["Nova", "Nova (a3@gpu)"] {
            let converted = |refusal: &str| relabeled(refusal, name, "a3@gpu", "a3@gpu-2");
            assert_eq!(
                converted(&format!("{name} (a3@gpu) cannot use /work/Nova (a3@gpu).")),
                format!("{name} (a3@gpu-2) cannot use /work/Nova (a3@gpu).")
            );
            assert_eq!(
                converted(&format!("This session is already open in {name} (a3@gpu).")),
                format!("This session is already open in {name} (a3@gpu-2).")
            );
            let only_a_path = "The folder /work/Nova (a3@gpu) does not exist.";
            assert_eq!(converted(only_a_path), only_a_path);
        }
    }

    /// LIFE-7, DAPI-13, DAPI-17, DAPI-22. Count the actual SQLite statements and acquisitions of
    /// the store connection mutex inside the projection, after the machine scope is resolved.
    #[tokio::test]
    async fn record_projections_use_one_launch_snapshot_for_every_nonempty_batch() {
        let person = Caller::Terminal {
            machine_id: MACHINE.into(),
        };
        for count in [0, 1, 500] {
            let folder = TestFolder::new(&format!("launch-projection-{count}"));
            let (records, network) = holder_with_records(count);
            let (control, _recovery) = control_of(&folder, records.clone(), network.clone());
            let selects = records.store().count_selects();
            let reads = || {
                (
                    selects.load(Ordering::Relaxed),
                    records.store().connection_locks(),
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
                    network.machines().into_iter().next().unwrap(),
                    MachineQueryStatus::Unavailable,
                )]
            };

            let before = reads();
            let roster = network
                .read_agent_records(&person, local_scope(), true, false, None)
                .await
                .unwrap();
            let list = agent_list_result(roster).agents;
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
            let lookup = network
                .read_agent_records(&person, local_scope(), false, false, None)
                .await
                .unwrap();
            assert_reads("local lookup records", before);
            assert_eq!(lookup.agents.len(), count);
            if count > 0 {
                let found = lookup::lookup(
                    "Worker 1",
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
                        machine_id: MACHINE.into(),
                        agent_id: "a1".into(),
                    },
                    root: wire::AgentRef {
                        machine_id: MACHINE.into(),
                        agent_id: "a1".into(),
                    },
                    yolo: false,
                };
                let filtered = network
                    .read_agent_records(&caller, local_scope(), true, false, None)
                    .await
                    .unwrap();
                assert_eq!(filtered.agents.len(), 1);
                assert_eq!(filtered.agents[0].info.reference.agent_id, "a1");
                let for_lookup = network
                    .read_agent_records(&caller, local_scope(), false, false, None)
                    .await
                    .unwrap();
                let error = lookup::lookup(
                    "Worker 2",
                    AgentKey::Name("Worker 2"),
                    &Reach::from(&caller),
                    OperationTarget::Inspect,
                    &for_lookup.agents,
                )
                .unwrap_err();
                assert_eq!(error.data.reason, Reason::Refused);
            }

            let before = reads();
            let peer = network.local_agent_records(&person, true).unwrap();
            assert_reads("peer roster", before);
            assert_eq!(peer.len(), count);
            for record in peer {
                assert_eq!(record.session_name, record.agent.session_name);
            }

            for agent in records.agents() {
                agent.mark_ended();
            }
            let before = reads();
            let resumed = control.resume_records().await.unwrap();
            assert_reads("local resume records", before);
            assert_eq!(resumed.len(), count);
            for record in resumed {
                let reference = record.agent.unwrap();
                let number: usize = reference.agent_id[1..].parse().unwrap();
                let name = (number % 2 == 1).then(|| format!("Conversation {number}"));
                assert_eq!(record.session_name, name);
            }
        }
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

    /// Names of the two peers in the test network.
    const PEERS: [&str; 2] = ["devbox", "gpu"];

    /// Connects both peers and returns the network and a receiver for requests sent to either peer.
    /// Each request comes with the name of the peer that received it.
    async fn connected_network() -> (
        Arc<Network>,
        mpsc::UnboundedReceiver<(&'static str, TargetRequest)>,
    ) {
        let (_, network) = holder_with_records(1);
        let (asked, requests) = mpsc::unbounded_channel();
        for (number, name) in (1..).zip(PEERS) {
            let peer = Connections::new(
                ConnectedMachine {
                    machine_id: format!("{number:08x}-0000-4000-8000-000000000000"),
                    boot_id: facade_base::system::random_uuid(),
                    name: name.into(),
                    build: facade_base::build::id(),
                    ssh_cleans_processes: None,
                },
                None,
                mpsc::unbounded_channel().0,
            );
            let asked = asked.clone();
            peer.set_target(move |request| asked.send((name, request)).is_ok());
            let (near, far) = duplex(4096);
            let here = network.connections.clone();
            for (local, remote, stream) in [(&here, &peer, near), (&peer, &here, far)] {
                let greeting = MachineGreeting {
                    machine: remote.local_hello(),
                    foreground: false,
                };
                let local = local.clone();
                tokio::spawn(async move {
                    let (read, write) = split(stream);
                    local
                        .accept_with_work(greeting, BufReader::new(read), write, None)
                        .await
                });
            }
        }
        let connected = async {
            while network.machines().len() <= PEERS.len() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        tokio::time::timeout(LIST_DEADLINE, connected)
            .await
            .expect("both machines connect");
        (network, requests)
    }

    /// NET-27. No agent matches on this machine or either of the two connected machines. The
    /// machines listed in `silent` do not answer the lookup.
    #[tokio::test(start_paused = true)]
    async fn net_27_a_lookup_without_a_match_is_unavailable_until_every_online_machine_answers() {
        let (network, mut requests) = connected_network().await;
        let caller = Caller::Terminal {
            machine_id: MACHINE.into(),
        };
        for input in ["Later", "a7"] {
            for silent in [&[][..], &["gpu"], &PEERS] {
                let target = wire::AgentTarget::Selector(input.into());
                let lookup = network.addressed_agent(&caller, target, OperationTarget::Inspect);
                let answers = async {
                    let mut unanswered = Vec::new();
                    for _ in PEERS {
                        let (name, request): (_, TargetRequest) = requests.recv().await.unwrap();
                        if silent.contains(&name) {
                            unanswered.push(request);
                        } else {
                            let _ = request.reply.send(TargetReply::Call(Ok(json!([]))));
                        }
                    }
                    unanswered
                };
                let both = async { tokio::join!(lookup, answers) };
                let (found, _unanswered) = tokio::time::timeout(2 * LIST_DEADLINE, both)
                    .await
                    .expect("the lookup asks both machines and ends");
                let error = found.unwrap_err();
                let reason = match silent {
                    [] => Reason::NotFound,
                    _ => Reason::Unavailable,
                };
                assert_eq!(error.data.reason, reason, "{input}, silent: {silent:?}");
                let unavailable = error.data.unavailable.iter();
                let unanswered: Vec<_> = unavailable
                    .flat_map(|unavailable| &unavailable.unanswered)
                    .map(|machine| &*machine.name)
                    .collect();
                assert_eq!(unanswered, silent, "{input}: {}", error.message);
            }
        }
    }

    /// NET-27. Look for `Later` on `gpu`, then for the literal name `Later@gpu` on any machine.
    /// `gpu` answers both searches or just the first. `devbox` never answers.
    #[tokio::test(start_paused = true)]
    async fn net_27_an_agent_found_on_its_machine_is_used_when_another_machine_does_not_answer() {
        use ProcessState::{Ended, Running};

        let (network, mut requests) = connected_network().await;
        let gpu = machine_selector("gpu").unwrap();
        let gpu = network.select_machine(gpu).unwrap().machine_id;
        let caller = Caller::Terminal {
            machine_id: MACHINE.into(),
        };
        for (names, process, replies, reason, expected) in [
            (&["Later"][..], Running, 2, None, &["a1@gpu"][..]),
            (&["Later@gpu"], Running, 2, None, &["a1@gpu"]),
            (&["Later"], Ended, 2, Some(Reason::Ended), &["a1@gpu"]),
            (
                &["Later", "Later@gpu"],
                Running,
                2,
                Some(Reason::AmbiguousReference),
                &["a1@gpu", "a2@gpu"],
            ),
            (&[], Running, 2, Some(Reason::Unavailable), &["devbox"]),
            (
                &["Later"],
                Running,
                1,
                Some(Reason::Unavailable),
                &["devbox", "gpu"],
            ),
        ] {
            let agents: Value = (1..)
                .zip(names)
                .map(|(number, name)| {
                    let id = format!("a{number}");
                    let mut info = agent(&id, name, None, &id, false);
                    info.machine_id.clone_from(&gpu);
                    info.process = process;
                    json!({ "agent": network.public_agent(info).unwrap(), "has_rule": true })
                })
                .collect();
            let target = wire::AgentTarget::Selector("Later@gpu".into());
            let lookup = network.addressed_agent(&caller, target, OperationTarget::Type);
            let answers = async {
                let (mut asked, mut unanswered) = (Vec::new(), Vec::new());
                let mut replies = vec![agents; replies];
                for _ in 0..3 {
                    let (name, request) = requests.recv().await.unwrap();
                    asked.push(name);
                    if name == "gpu"
                        && let Some(agents) = replies.pop()
                    {
                        let _ = request.reply.send(TargetReply::Call(Ok(agents)));
                    } else {
                        unanswered.push(request);
                    }
                }
                asked.sort_unstable();
                (asked, unanswered)
            };
            let both = async { tokio::join!(lookup, answers) };
            let (found, (asked, _unanswered)) = tokio::time::timeout(2 * LIST_DEADLINE, both)
                .await
                .expect("the lookup asks three times and ends");
            let (failure, named) = match found {
                Ok(agent) => (None, vec![network.agent_address(&agent).unwrap()]),
                Err(error) => {
                    let agents = error.data.agents.into_iter().map(|agent| agent.address);
                    let unavailable = error.data.unavailable.into_iter();
                    let machines = unavailable
                        .flat_map(|unavailable| unavailable.unanswered)
                        .map(|machine| machine.name);
                    (Some(error.data.reason), agents.chain(machines).collect())
                }
            };
            let case = format!("{names:?} on gpu, {process:?}, replies: {replies}");
            assert_eq!(asked, ["devbox", "gpu", "gpu"], "{case}");
            assert_eq!(failure, reason, "{case}");
            assert_eq!(named, expected, "{case}");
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
        let not_found = || lookup::no_agent("Later");
        let awake = [row("devbox", MachineState::Online)];
        let error = name_unsearched(not_found(), "Later", &awake);
        assert_eq!(error.message, "No agent or guest matches \"Later\".");
        assert!(error.data.machines.is_empty());

        let one = [
            row("devbox", MachineState::Online),
            row("ssh-us", MachineState::Sleeping),
        ];
        let error = name_unsearched(not_found(), "Later", &one);
        assert_eq!(
            error.message,
            "No agent or guest matches \"Later\". ssh-us is sleeping and was not searched; use \
             Later@ssh-us to target it, or run 'facade resume' to list resumable agents and \
             sessions there."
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
                 resumable agents and sessions there."
            ),
            "{}",
            error.message
        );

        let mut relayed = row("ssh-us", MachineState::Unreachable);
        relayed.error = Some("Could not reach laptop: it is not connected.".into());
        let error = name_unsearched(not_found(), "us-pi", &[relayed]);
        assert_eq!(
            error.message,
            "No agent or guest matches \"Later\". ssh-us could not be searched: Could not reach \
             laptop: it is not connected."
        );
        assert_eq!(error.data.machines.len(), 1);

        let quiet = row("ssh-us", MachineState::Connecting);
        let error = name_unsearched(not_found(), "Later", &[quiet]);
        assert!(
            error
                .message
                .ends_with("ssh-us could not be searched: it could not be reached."),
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
        let not_found = lookup::no_agent("mix-eu");
        let wire = project_error(name_unsearched(not_found, "mix-eu", &[newer]));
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
