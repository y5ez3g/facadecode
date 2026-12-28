//! Selecting saved sessions and resuming a single agent on the machine that owns it.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use facade_base::address::{AgentAddress, AgentKey, parse_agent_address};
use facade_base::api_v1::{
    NoArgs, Size,
    daemon::{self as wire, Caller},
};
use facade_base::files::check_folder;
use facade_base::model::agent::{HowEnded, ManagedAgent, is_session_id};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::terminal::TerminalColors;
use facade_base::model::{
    agent::SessionMatch,
    machine::{MachineQueryResult, MachineState},
};
use facade_base::process::ProcessState;
use facade_base::ssh::RemoteStart;
use facade_base::task::blocking_in_place;
use facade_base::test_points::gate_for_test;
use facade_base::{model::agent::AgentRef, model::machine::MachineQueryStatus};
use facade_kernel::interface::entries;
use facade_kernel::interface::launch::LaunchOrigin;
use facade_kernel::runtime::{LaunchRequest, ProgramRequest, RunRequest, StartSlot};
use tokio::task::JoinSet;

use crate::control::launch::StartRequest;
use crate::control::runs::ResumeLogin;
use crate::control::start::StartOrigin;
use crate::control::startup_slots::StartupWait;
use crate::control::{Control, launch};
use crate::network::{
    CallContext, CallProgress, LIST_DEADLINE, OperationTarget, Query, Reach, is_uuid_v4, lookup,
    lookup_matches, machine_query_failure, machine_query_result, project_machine_query,
    require_person, sender_from,
};
use crate::records::api::decode_value;
use crate::records::{AgentHandle, Work, api, catalog, cli_if_valid};

#[derive(Default)]
struct ResumeFilter {
    folder: Option<String>,
    all: bool,
}

struct ResumeSelector {
    reference: String,
    machine: Option<String>,
    folder: Option<String>,
}

struct ResumeRequest {
    target: ResumeSelector,
    machine_id: Option<String>,
    env: BTreeMap<String, String>,
    colors: Option<TerminalColors>,
    unattended: bool,
    cols: u16,
    rows: u16,
}

struct RestartRequest {
    env: BTreeMap<String, String>,
    /// `env` came from this machine's login shell rather than from a terminal.
    from_login_shell: bool,
    unattended: bool,
    cols: u16,
    rows: u16,
    /// None keeps the colors the agent's screen already has.
    colors: Option<TerminalColors>,
    wait: StartupWait,
}

/// A resumable agent or saved session as the resume list shows it, and its address here.
#[derive(Clone)]
struct ResumeCandidate {
    address: String,
    listed: wire::ResumeCandidate,
}

impl ResumeCandidate {
    /// Takes a candidate that another machine listed. Its target gives its address here. The
    /// target this machine passes on is the agent the candidate names, or its session if it names
    /// none.
    fn received(mut listed: wire::ResumeCandidate) -> Result<Self, ErrorBody> {
        let address = match listed.target {
            wire::ResumeTarget::Agent { reference } => api::agent_ref(reference).exact_address(),
            wire::ResumeTarget::Session { cli, session, .. } => format!("{cli}:{session}"),
            wire::ResumeTarget::Selector { .. } => {
                return Err(ErrorBody::invalid_argument(
                    "Expected an exact resume target",
                ));
            }
        };
        listed.target = match &listed.agent {
            Some(agent) => wire::ResumeTarget::Agent {
                reference: agent.clone(),
            },
            None => wire::ResumeTarget::Session {
                machine_id: listed.machine_id.clone(),
                cli: listed.cli.clone(),
                session: listed.session.clone(),
                folder: listed.folder.clone(),
            },
        };
        Ok(Self { address, listed })
    }
}

fn received_candidates(value: serde_json::Value) -> Result<Vec<ResumeCandidate>, ErrorBody> {
    decode_value::<Vec<wire::ResumeCandidate>>(value)?
        .into_iter()
        .map(ResumeCandidate::received)
        .collect()
}

#[derive(serde::Deserialize)]
struct ResumeListReply {
    items: Vec<wire::ResumeCandidate>,
    machines: Vec<MachineQueryResult>,
}

impl Control {
    /// Lists the agents and saved sessions that `caller` can resume within the scope of `request`.
    pub(crate) async fn resume_candidates(
        self: &Arc<Self>,
        caller: &Caller,
        request: wire::ResumeListArgs,
        forwarded: bool,
    ) -> Result<wire::ResumeListResult, ErrorBody> {
        require_person(caller)?;
        let scope = request.scope.unwrap_or(wire::Scope::Local);
        let reachable = matches!(scope, wire::Scope::Reachable);
        let machine = match scope {
            wire::Scope::Machine { machine } => Some(machine),
            _ => None,
        };
        if forwarded && (reachable || machine.is_some()) {
            return Err(ErrorBody::invalid_argument(
                "A forwarded resume list needs local scope",
            ));
        }
        let named_records = machine.is_some() && request.folder.is_none();
        let mut args = ResumeFilter {
            folder: request.folder,
            all: named_records || matches!(request.folder_scope, Some(wire::FolderScope::All)),
        };
        let selected = if forwarded {
            None
        } else {
            self.network.machine_for(machine.as_deref())?
        };
        // Once a machine's route is open, a person's resume list waits LIST_DEADLINE for that
        // machine's sessions, as a query does. A peer that went silent leaves its session open
        // until the transport gives up, which can take minutes on the end that did not dial.
        // Waking the machine is not bounded.
        let wait = Query::Resume.wakes(caller).then_some(LIST_DEADLINE);
        if let Some(id) = selected
            .as_ref()
            .filter(|id| *id != self.records.machine_id())
        {
            self.network
                .open_route(id, caller, RemoteStart::WakeOnly)
                .await?;
            let (mut items, mut machines) = if named_records {
                let reply = self
                    .network
                    .call::<wire::InternalResumeRecords>(id, caller, NoArgs {}, wait)
                    .await?;
                let items = received_candidates(reply)?;
                let machines = self
                    .network
                    .public_machines()?
                    .into_iter()
                    .filter(|row| row.machine_id == *id)
                    .map(|row| machine_query_result(row, MachineQueryStatus::Answered))
                    .collect();
                (items, machines)
            } else {
                let reply: ResumeListReply = decode_value(
                    self.network
                        .call::<wire::AgentResumeList>(
                            id,
                            caller,
                            wire::ResumeListArgs {
                                scope: None,
                                folder: args.folder,
                                folder_scope: args.all.then_some(wire::FolderScope::All),
                            },
                            wait,
                        )
                        .await?,
                )?;
                let items = reply
                    .items
                    .into_iter()
                    .map(ResumeCandidate::received)
                    .collect::<Result<Vec<_>, _>>()?;
                (items, reply.machines)
            };
            for item in &mut items {
                self.project_resume_candidate(item, true)?;
            }
            let visible = self.network.machine_identities()?;
            for row in &mut machines {
                project_machine_query(row, &visible);
            }
            return Ok(wire::ResumeListResult {
                items: items.into_iter().map(|item| item.listed).collect(),
                machines: machines.into_iter().map(api::machine_query).collect(),
            });
        }

        let rows = if reachable {
            let wake = Query::Resume.wakes(caller);
            self.network
                .query_machine_states(None, caller, wake, None)
                .await?
        } else {
            self.network
                .public_machines()?
                .into_iter()
                .map(|row| machine_query_result(row, MachineQueryStatus::Unavailable))
                .collect()
        };
        if reachable && !args.all && args.folder.is_none() {
            args.folder = Some(launch::read_login_environment().await?.home);
        }
        let mut local = self
            .local_resume_candidates(
                &args,
                !named_records,
                matches!(caller, Caller::Terminal { .. }),
            )
            .await?;
        let mut machines = Vec::new();
        let mut jobs = JoinSet::new();
        for mut row in rows {
            if row.machine_id == self.records.machine_id() {
                row.status = MachineQueryStatus::Answered;
                machines.push(row);
            } else if reachable {
                if row.state != MachineState::Online {
                    machines.push(row);
                    continue;
                }
                let (control, caller) = (self.clone(), caller.clone());
                jobs.spawn(async move {
                    let reply = control
                        .network
                        .call::<wire::InternalResumeRecords>(
                            &row.machine_id,
                            &caller,
                            NoArgs {},
                            wait,
                        )
                        .await
                        .and_then(received_candidates);
                    (row, reply)
                });
            }
        }
        while let Some(task) = jobs.join_next().await {
            let (mut query, result) = task.map_err(ErrorBody::internal)?;
            match result {
                Ok(items) => {
                    query.status = MachineQueryStatus::Answered;
                    for mut item in items.into_iter().filter(|item| {
                        item.listed.machine_id == query.machine_id
                            && (args.all
                                || args.folder.as_deref() == Some(item.listed.folder.as_str()))
                    }) {
                        self.project_resume_candidate(&mut item, true)?;
                        local.push(item);
                    }
                }
                Err(error) => {
                    query.status = machine_query_failure(&error);
                    query.error = Some(error.message);
                }
            }
            machines.push(query);
        }
        sort_newest_first(&mut local);
        machines.sort_by(|a, b| a.machine_id.cmp(&b.machine_id));
        Ok(wire::ResumeListResult {
            items: local.into_iter().map(|item| item.listed).collect(),
            machines: machines.into_iter().map(api::machine_query).collect(),
        })
    }

    /// Returns resumable agents from all folders on this machine for another machine's list.
    pub(crate) async fn resume_records(
        self: &Arc<Self>,
    ) -> Result<Vec<wire::ResumeCandidate>, ErrorBody> {
        let every = ResumeFilter {
            folder: None,
            all: true,
        };
        let records = self.local_resume_candidates(&every, false, false).await?;
        Ok(records.into_iter().map(|item| item.listed).collect())
    }

    async fn local_resume_candidates(
        self: &Arc<Self>,
        args: &ResumeFilter,
        include_sessions: bool,
        include_labels: bool,
    ) -> Result<Vec<ResumeCandidate>, ErrorBody> {
        let login = ResumeLogin::new();
        let folder = match (&args.folder, include_sessions || !args.all) {
            (Some(folder), _) => Some(PathBuf::from(folder)),
            (None, true) => Some(PathBuf::from(&self.resume_login(&login).await?.home)),
            (None, false) => None,
        };
        if let Some(folder) = &folder
            && (!folder.is_absolute() || !folder.is_dir())
        {
            return Err(ErrorBody::invalid_argument(format!(
                "{} is not an available folder",
                folder.display()
            )));
        }
        let mut items = Vec::new();
        let used: BTreeSet<_> = self
            .held_sessions()
            .into_iter()
            .map(|(rule, session, _)| (rule, session))
            .collect();
        let mut candidates = Vec::new();
        for agent in self.records.agents() {
            // SHELL-14: a run whose stop was accepted is offered, as its resume waits for its end.
            let (info, stop_pending) = agent.stop_projection();
            let Some(session) = info.session.clone() else {
                continue;
            };
            let Some(rule_name) = agent.rule() else {
                continue;
            };
            if (info.process != ProcessState::Ended && !stop_pending)
                || (!args.all
                    && folder.as_ref().is_some_and(|folder| {
                        facade_base::files::folder_key(folder)
                            != facade_base::files::folder_key(Path::new(&info.cwd))
                    }))
            {
                continue;
            }
            // An agent of a CLI rule this build no longer has, as Cursor's `agent`, cannot be
            // resumed, so it is not offered (LIFE-23).
            let Some(cli) = cli_if_valid(Some(rule_name)) else {
                continue;
            };
            candidates.push((agent, info, session, cli, stop_pending));
        }

        let mut addresses = self.network.agent_addresses()?;
        let mut projection = self
            .network
            .agent_projection(candidates.iter().map(|(_, info, ..)| info), &mut addresses)?;
        for (agent, info, session, cli, stop_pending) in candidates {
            let launch = projection.take_launch(&info);
            if cli.requires_saved_session()
                && self
                    .native_session(&agent, &info, &login, launch.options.as_ref())
                    .await
                    .is_none()
            {
                continue;
            }
            // DAPI-22: use the committed name alongside the details used to check eligibility.
            let info = projection.agent_with_launch(info, launch)?;
            items.push(ResumeCandidate {
                address: info.address,
                listed: wire::ResumeCandidate {
                    target: wire::ResumeTarget::Agent {
                        reference: info.reference.clone(),
                    },
                    cli: info.cli,
                    folder: info.cwd,
                    machine_id: self.records.machine_id().to_owned(),
                    session,
                    session_selector: None,
                    agent: Some(info.reference),
                    name: Some(info.name),
                    stopped: stop_pending
                        || info.state_detail.as_ref().and_then(|detail| detail.how)
                            == Some(HowEnded::Stopped),
                    title: info.title,
                    session_name: info.session_name,
                    at: match info.exit {
                        Some(exit) => Some(exit.at),
                        None => stop_pending.then(facade_base::time::iso_now),
                    },
                },
            });
        }
        if let Some(folder) = &folder
            && include_sessions
        {
            let environment = self.resume_login(&login).await?.environment.clone();
            let sessions = self.saved_candidates(folder, environment, None, true)?;
            // START-49: even saved sessions already held by an agent count toward collisions.
            let prefixes = saved_session_prefixes(&sessions);
            let mut seen = BTreeSet::new();
            for (rule, item) in &sessions {
                let key = (rule.clone(), item.listed.session.clone());
                if !used.contains(&key) && seen.insert(key) {
                    let mut item = item.clone();
                    let selector = saved_session_selector(&item.listed.session, &prefixes);
                    item.listed.session_selector = Some(selector);
                    if !include_labels {
                        item.listed.session_name = None;
                    }
                    self.project_resume_candidate(&mut item, false)?;
                    items.push(item);
                }
            }
        }
        sort_newest_first(&mut items);
        Ok(items)
    }

    /// Resumes an agent or saved session for `caller` on the machine that holds it.
    pub(crate) async fn resume(
        self: &Arc<Self>,
        caller: &Caller,
        mut args: wire::ResumeArgs,
        context: CallContext,
    ) -> Result<wire::ResumeResult, ErrorBody> {
        let forwarded = context.incoming.is_some();
        let wait = StartupWait {
            cancel: context.cancel,
            queued: context.progress.and_then(CallProgress::startup),
        };
        require_person(caller)?;
        launch::check_size(args.size.cols, args.size.rows)?;
        let colors = launch::shell_launch_colors(caller, args.env.as_mut());
        let unattended = launch::shell_unattended(caller, args.env.as_mut());
        let exact_machine = match &args.target {
            wire::ResumeTarget::Agent { reference } => Some(reference.machine_id.clone()),
            wire::ResumeTarget::Session { machine_id, .. } => Some(machine_id.clone()),
            wire::ResumeTarget::Selector {
                scope: Some(wire::SingleMachineScope::Local),
                ..
            } => Some(self.records.machine_id().to_owned()),
            wire::ResumeTarget::Selector { .. } => None,
        };
        if let Some(id) = exact_machine
            .as_ref()
            .filter(|id| *id != self.records.machine_id())
        {
            if !is_uuid_v4(id) {
                return Err(ErrorBody::invalid_argument(
                    "resume requires a full machine ID",
                ));
            }
            return self
                .forward_resume(
                    id,
                    caller,
                    args.target,
                    args.size,
                    launch::launch_environment(colors.as_ref(), unattended),
                    wait,
                )
                .await;
        }
        let (target, exact_session) = match args.target {
            wire::ResumeTarget::Agent { reference } => {
                let id = reference.agent_id;
                if !matches!(
                    parse_agent_address(&id),
                    Ok(AgentAddress::Local(AgentKey::Number(number))) if number == id
                ) {
                    return Err(ErrorBody::invalid_argument(
                        "resume requires an exact agent ID",
                    ));
                }
                (
                    ResumeSelector {
                        reference: id,
                        machine: None,
                        folder: None,
                    },
                    None,
                )
            }
            wire::ResumeTarget::Session {
                cli,
                session,
                folder,
                ..
            } => {
                if cli.is_empty()
                    || catalog().canonical_session_id(&session).as_deref() != Some(session.as_str())
                    || !Path::new(&folder).is_absolute()
                {
                    return Err(ErrorBody::invalid_argument(
                        "resume requires a full session ID and an absolute folder path",
                    ));
                }
                (
                    ResumeSelector {
                        reference: session.clone(),
                        machine: None,
                        folder: Some(folder),
                    },
                    Some((cli, session)),
                )
            }
            wire::ResumeTarget::Selector {
                selector,
                scope,
                folder,
            } => (
                ResumeSelector {
                    reference: selector,
                    machine: api::single_machine(scope),
                    folder,
                },
                None,
            ),
        };
        self.resume_request(
            caller,
            ResumeRequest {
                target,
                machine_id: exact_machine,
                env: args.env.unwrap_or_default(),
                colors,
                unattended,
                cols: args.size.cols,
                rows: args.size.rows,
            },
            forwarded,
            exact_session,
            wait,
        )
        .await
    }

    async fn resume_request(
        self: &Arc<Self>,
        caller: &Caller,
        args: ResumeRequest,
        forwarded: bool,
        exact_session: Option<(String, String)>,
        wait: StartupWait,
    ) -> Result<wire::ResumeResult, ErrorBody> {
        let size = Size {
            cols: args.cols,
            rows: args.rows,
        };
        let selected = match args.machine_id.as_ref() {
            Some(id) => Some(id.clone()),
            None => self.network.machine_for(args.target.machine.as_deref())?,
        };
        if let Some(id) = selected
            .as_ref()
            .filter(|id| *id != self.records.machine_id())
        {
            let target = self.remote_resume_target(caller, id, &args.target).await?;
            return self
                .forward_resume(
                    id,
                    caller,
                    target,
                    size,
                    launch::launch_environment(args.colors.as_ref(), args.unattended),
                    wait,
                )
                .await;
        }

        let input = args
            .target
            .reference
            .trim_matches(facade_base::model::space::is_space);
        let syntax = exact_session
            .is_none()
            .then(|| parse_agent_address(input))
            .transpose()
            .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
        let agent = if let Some(syntax) = syntax {
            match syntax {
                AgentAddress::Local(AgentKey::Number(number)) if selected.is_some() => {
                    Ok(AgentRef {
                        agent_id: number.into(),
                        machine_id: self.records.machine_id().to_owned(),
                    })
                }
                _ if selected.is_some() || forwarded => {
                    let key = self.resume_key(syntax, self.records.machine_id())?;
                    let cards = self.network.lookup_candidates(
                        self.records.agents().iter(),
                        &Reach::All,
                        false,
                        &mut self.network.agent_addresses()?,
                    )?;
                    lookup(
                        input,
                        key,
                        &Reach::from(caller),
                        OperationTarget::Resume,
                        &cards,
                    )
                }
                _ => {
                    self.network
                        .addressed_agent(
                            caller,
                            wire::AgentTarget::Selector(input.to_owned()),
                            OperationTarget::Resume,
                        )
                        .await
                }
            }
        } else {
            Err(ErrorBody::new(Reason::NotFound, "Expected a saved session"))
        };
        let session_selector = exact_session
            .as_ref()
            .map(|(cli, id)| (Some(cli.as_str()), id.clone()))
            .or_else(|| session_selector(input, &agent));
        // A session an agent's record holds names that agent, as the resume list shows it.
        let held = if exact_session.is_none() {
            self.held_sessions()
        } else {
            Vec::new()
        };
        let agent = match (agent, &session_selector) {
            (Err(error), Some((cli, id))) if error.data.reason == Reason::NotFound => {
                let holders = held
                    .iter()
                    .filter(|(_, session, agent)| {
                        matches_session(session, id)
                            && cli.is_none_or(|cli| cli == agent.info().cli)
                    })
                    .map(|(.., agent)| agent);
                let holders = self.network.lookup_candidates(
                    holders,
                    &Reach::All,
                    false,
                    &mut self.network.agent_addresses()?,
                )?;
                if holders.is_empty() {
                    Err(error)
                } else {
                    let reach = Reach::from(caller);
                    let key = AgentKey::Name(input);
                    lookup_matches(input, key, &reach, OperationTarget::Resume, holders.iter())
                }
            }
            (agent, _) => agent,
        };
        let (candidate, session_env, from_login_shell) = if let Some((cli, id)) = &session_selector
        {
            let folder = args.target.folder.clone().or_else(|| {
                (!forwarded)
                    .then(|| facade_base::system::env_var(&args.env, "PWD").map(str::to_owned))
                    .flatten()
            });
            let (given, from_login_shell) = resume_environment(forwarded, &args.env);
            let (env, folder) = self.launch_context(folder, given).await?;
            let path = Path::new(&folder);
            if !path.is_absolute() || !path.is_dir() {
                return Err(ErrorBody::invalid_argument(format!(
                    "{folder} is not an available folder"
                )));
            }
            // A session whose CLI cannot start here is still found, so the start says why.
            let candidates = self.saved_candidates(path, env.clone(), *cli, false)?;
            let matches: Vec<_> = matching_sessions(&candidates, id, exact_session.is_none())
                .filter(|(rule, item)| {
                    !held.iter().any(|(held_rule, session, _)| {
                        held_rule == rule && *session == item.listed.session
                    })
                })
                .collect();
            if matches.len() > 1 {
                let mut error = several_sessions(input);
                for (_, item) in matches {
                    error.data.candidates.push(item.address.clone());
                    error.data.sessions.push(session_match(item));
                }
                return Err(error);
            }
            (
                matches.first().map(|(_, item)| item.clone()),
                env,
                from_login_shell,
            )
        } else {
            (None, BTreeMap::new(), false)
        };
        let agent = match (agent, candidate) {
            (Ok(agent), Some(session)) => {
                let mut error = agent_and_session(input);
                error.data.agents = (self.records.agent(&agent.agent_id))
                    .and_then(|agent| self.network.agent_label(&agent).ok())
                    .into_iter()
                    .collect();
                error.data.sessions.push(session_match(&session));
                error.data.candidates = vec![self.network.agent_address(&agent)?, session.address];
                return Err(error);
            }
            (Ok(agent), None) => agent,
            (Err(error), Some(session)) if error.data.reason == Reason::NotFound => {
                let session = session.listed;
                let origin = StartOrigin {
                    deadline: None,
                    caller: caller.clone(),
                    sender: sender_from(caller, None),
                    launch: LaunchOrigin::Person,
                    unattended: args.unattended,
                    wait,
                };
                let started = self
                    .start_once(
                        StartRequest {
                            cli: session.cli,
                            args: Vec::new(),
                            folder: Some(session.folder),
                            worktree: None,
                            model: None,
                            effort: None,
                            name: None,
                            prompt: None,
                            env: session_env,
                            from_login_shell,
                            cols: args.cols,
                            rows: args.rows,
                            colors: args.colors.unwrap_or_default(),
                            call_id: None,
                            result_message: None,
                            request_id: None,
                        },
                        origin,
                        Some(session.session),
                    )
                    .await?;
                return Ok(wire::ResumeResult {
                    agent: self.network.public_agent(started.agent)?,
                    from_saved_session: Some(true),
                    outside_desktop: self.outside_desktop,
                });
            }
            (Err(error), None)
                if error.data.reason == Reason::NotFound && session_selector.is_some() =>
            {
                return Err(ErrorBody::new(
                    Reason::SessionNotFound,
                    format!("No saved session {input} was found in that folder"),
                ));
            }
            (Err(error), _) => return Err(error),
        };
        if agent.machine_id != self.records.machine_id() {
            let target = wire::ResumeTarget::Agent {
                reference: api::wire_ref(&agent),
            };
            return self
                .forward_resume(
                    &agent.machine_id,
                    caller,
                    target,
                    size,
                    launch::launch_environment(args.colors.as_ref(), args.unattended),
                    wait,
                )
                .await;
        }

        let handle = self
            .network
            .local_target(caller, &agent, OperationTarget::Resume)?;
        let (given, from_login_shell) = resume_environment(forwarded, &args.env);
        let (env, _) = self.launch_context(Some(handle.info().cwd), given).await?;
        let resumed = self
            .resume_agent(
                &handle,
                RestartRequest {
                    env,
                    from_login_shell,
                    unattended: args.unattended,
                    cols: args.cols,
                    rows: args.rows,
                    colors: args.colors,
                    wait,
                },
            )
            .await
            .map_err(|error| self.network.with_agent_error(&handle, error))?;
        Ok(wire::ResumeResult {
            agent: self.network.public_agent(resumed)?,
            from_saved_session: None,
            outside_desktop: self.outside_desktop,
        })
    }

    fn resume_key<'a>(
        &self,
        address: AgentAddress<'a>,
        machine_id: &str,
    ) -> Result<AgentKey<'a>, ErrorBody> {
        match address {
            AgentAddress::Local(key) => Ok(key),
            AgentAddress::Qualified { agent, machine, .. }
                if self.network.select_machine(machine)?.machine_id == machine_id =>
            {
                Ok(agent)
            }
            AgentAddress::Qualified { .. } => Err(ErrorBody::invalid_argument(
                "The agent address names a different machine",
            )),
        }
    }

    async fn remote_resume_target(
        self: &Arc<Self>,
        caller: &Caller,
        id: &str,
        selector: &ResumeSelector,
    ) -> Result<wire::ResumeTarget, ErrorBody> {
        let input = selector
            .reference
            .trim_matches(facade_base::model::space::is_space);
        let syntax = parse_agent_address(input)
            .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
        let mut records = Vec::new();
        let agent = match self.resume_key(syntax, id)? {
            AgentKey::Number(agent_id) => Ok(AgentRef {
                agent_id: agent_id.into(),
                machine_id: id.into(),
            }),
            key => {
                self.network
                    .open_route(id, caller, RemoteStart::WakeOrInstall)
                    .await?;
                records = self.network.query_agents(caller, id, false).await?.agents;
                lookup(
                    input,
                    key,
                    &Reach::from(caller),
                    OperationTarget::Resume,
                    &records,
                )
            }
        };
        if let Err(error) = &agent
            && error.data.reason != Reason::NotFound
        {
            return Err(error.clone());
        }
        let Some((cli, session)) = session_selector(input, &agent) else {
            return agent.map(|agent| wire::ResumeTarget::Agent {
                reference: api::wire_ref(&agent),
            });
        };
        if let (Some(cli), Some(folder)) = (cli, selector.folder.as_ref())
            && agent
                .as_ref()
                .is_err_and(|error| error.data.reason == Reason::NotFound)
        {
            return Ok(wire::ResumeTarget::Session {
                machine_id: id.into(),
                cli: cli.into(),
                session,
                folder: folder.clone(),
            });
        }
        let reply: ResumeListReply = decode_value(
            self.network
                .call::<wire::AgentResumeList>(
                    id,
                    caller,
                    wire::ResumeListArgs {
                        scope: None,
                        folder: selector.folder.clone(),
                        folder_scope: None,
                    },
                    None,
                )
                .await?,
        )?;
        let items = reply
            .items
            .into_iter()
            .map(ResumeCandidate::received)
            .collect::<Result<Vec<_>, _>>()?;
        let mut sessions: Vec<_> = items
            .into_iter()
            .filter(|item| {
                item.listed.machine_id == id
                    && item.listed.agent.is_none()
                    && cli.is_none_or(|cli| cli == item.listed.cli)
                    && matches_session(&item.listed.session, &session)
            })
            .collect();
        if sessions.len() > 1 || (agent.is_ok() && !sessions.is_empty()) {
            let mut error = match &agent {
                Ok(_) => agent_and_session(input),
                Err(_) => several_sessions(input),
            };
            if let Ok(agent) = agent {
                let labels = records.iter().map(|record| record.label());
                error.data.agents = labels.filter(|label| label.reference == agent).collect();
                error
                    .data
                    .candidates
                    .push(self.network.agent_address(&agent)?);
            }
            for session in sessions {
                error.data.sessions.push(session_match(&session));
                error.data.candidates.push(session.address);
            }
            return Err(error);
        }
        if let Some(session) = sessions.pop() {
            return Ok(session.listed.target);
        }
        agent
            .map(|agent| wire::ResumeTarget::Agent {
                reference: api::wire_ref(&agent),
            })
            .map_err(|error| {
                if error.data.reason == Reason::NotFound {
                    ErrorBody::new(
                        Reason::SessionNotFound,
                        format!("No saved session {input} was found in that folder"),
                    )
                } else {
                    error
                }
            })
    }

    async fn forward_resume(
        &self,
        id: &str,
        caller: &Caller,
        target: wire::ResumeTarget,
        size: Size,
        env: Option<wire::Environment>,
        mut wait: StartupWait,
    ) -> Result<wire::ResumeResult, ErrorBody> {
        self.network
            .open_route(id, caller, RemoteStart::WakeOrInstall)
            .await?;
        let expected_agent = match &target {
            wire::ResumeTarget::Agent { reference } => Some(reference.agent_id.clone()),
            _ => None,
        };
        let args = wire::ResumeArgs { target, size, env };
        let request = api::forward(caller, api::call::<wire::AgentResume>(args), None);
        let forwarding = self.network.forward(
            id,
            request,
            None,
            wait.queued.take().map(CallProgress::StartupQueued),
        );
        let reply = tokio::select! {
            biased;
            () = wait.cancel.requested() => {
                return Err(ErrorBody::new(Reason::Cancelled, "The resume call was cancelled"));
            }
            result = forwarding => result?,
        };
        let mut result: wire::ResumeResult = decode_value(reply)?;
        if result.agent.reference.machine_id != id
            || expected_agent.is_some_and(|agent_id| result.agent.reference.agent_id != agent_id)
        {
            return Err(ErrorBody::refused(
                "The machine returned a different resume target",
            ));
        }
        result.agent.address = self
            .network
            .agent_address(&api::agent_ref(result.agent.reference.clone()))?;
        result.from_saved_session = result.from_saved_session.filter(|saved| *saved);
        Ok(result)
    }

    fn project_resume_candidate(
        &self,
        item: &mut ResumeCandidate,
        remote: bool,
    ) -> Result<(), ErrorBody> {
        if let Some(agent) = &item.listed.agent {
            let agent = api::agent_ref(agent.clone());
            item.address = self.network.agent_address(&agent)?;
        } else if remote {
            self.network.machine_address_part(&item.listed.machine_id)?;
        }
        Ok(())
    }

    /// The sessions that agents' records hold, by rule and session ID, with their agents. Resume
    /// lists and resumes such a session as its agent, never as a saved session.
    fn held_sessions(&self) -> Vec<(String, String, AgentHandle)> {
        self.records
            .agents()
            .into_iter()
            .filter_map(|agent| Some((agent.rule()?.to_owned(), agent.info().session?, agent)))
            .collect()
    }

    /// The saved sessions in `folder` of the configured CLIs, or of `cli` alone. With
    /// `runnable_only`, as for a listing, only those whose program starts there with `env`.
    fn saved_candidates(
        &self,
        folder: &Path,
        env: BTreeMap<String, String>,
        cli: Option<&str>,
        runnable_only: bool,
    ) -> Result<Vec<(String, ResumeCandidate)>, ErrorBody> {
        let settings = launch::read_settings()?;
        let entries = entries::read(catalog(), &settings);
        blocking_in_place(|| {
            let mut items = Vec::new();
            for entry in entries
                .iter()
                .filter(|entry| cli.is_none_or(|cli| cli == entry.name))
            {
                let Some(built_in) = entry.cli() else {
                    continue;
                };
                let effective = entry.environment(&env);
                if !entry.enabled
                    || !entry.problems_with(&env).is_empty()
                    || (runnable_only && entry.find_program(folder, &effective, None).is_err())
                {
                    continue;
                }
                let options = entry.launch_options(None, None, &[])?;
                for session in built_in.saved_sessions(folder, &effective, &options.args)? {
                    let folder = session.folder.display().to_string();
                    let machine_id = self.records.machine_id().to_owned();
                    items.push((
                        built_in.name().to_owned(),
                        ResumeCandidate {
                            address: format!("{}:{}", entry.name, session.id),
                            listed: wire::ResumeCandidate {
                                target: wire::ResumeTarget::Session {
                                    machine_id: machine_id.clone(),
                                    cli: entry.name.clone(),
                                    session: session.id.clone(),
                                    folder: folder.clone(),
                                },
                                cli: entry.name.clone(),
                                machine_id,
                                session: session.id,
                                session_selector: None,
                                folder,
                                agent: None,
                                name: None,
                                stopped: false,
                                session_name: session.title.clone(),
                                title: session.title,
                                at: session.modified_at.map(facade_base::time::iso_time),
                            },
                        },
                    ));
                }
            }
            Ok(items)
        })
    }

    /// Resumes an ended agent in its recorded folder and session. An overlapping request returns
    /// the current record if a new run was installed while it waited.
    async fn resume_agent(
        self: &Arc<Self>,
        agent: &AgentHandle,
        args: RestartRequest,
    ) -> Result<ManagedAgent, ErrorBody> {
        let id = agent.id().to_string();
        let unavailable = |message: String| ErrorBody::new(Reason::Unavailable, message);
        let busy =
            || (self.network).agent_refusal(agent, Reason::Unavailable, "is already running.");
        let (mut when_called, mut then) = agent.installed_record();
        // SHELL-14: a resume right after an accepted stop waits until that stop settles.
        if then.process == ProcessState::Running
            && let Some(stop) = agent.pending_stop(when_called)
        {
            let _ = stop.wait().await;
            (when_called, then) = agent.installed_record();
        }
        if then.process == ProcessState::Running {
            return Err(busy());
        }
        let _changing = agent.lock_run_change().await;
        if self.records.agent(&id).is_none() {
            return Err(ErrorBody::new(
                Reason::NotFound,
                format!("Agent {id} is no longer listed"),
            ));
        }
        let (installed, info) = agent.installed_record();
        if installed != when_called {
            return Ok(info);
        }
        let Some(_starting) = self.records.lifecycle().begin(Work::Start) else {
            return Err(unavailable(
                "Facade Framework is shutting down; resume the agent after it is available".into(),
            ));
        };
        let Some(rule_name) = agent.rule() else {
            return Err(unavailable(format!(
                "{id} was not started by a CLI rule, so Facade Framework cannot resume it"
            )));
        };
        let cli = (catalog().get(rule_name))
            .map_err(|error| unavailable(format!("cannot resume the agent because {error}")))?
            .ok_or_else(|| {
                unavailable(format!("{id}'s CLI rule {rule_name} is not in this build"))
            })?;
        // LIFE-25: a resume continues the session that the ended run saved last, so the record is
        // read once that run is over.
        let drained = agent.runs()?.wait_drained().await?;
        let info = agent.info();
        let _session_claim = (info.session.as_deref())
            .map(|session| self.claim_session(&id, rule_name, session, true))
            .transpose()?;
        blocking_in_place(|| check_folder(Path::new(&info.cwd))).map_err(unavailable)?;
        // A resume is a new launch: YOLO and the entry come from the settings file as it is now,
        // the entry of the same kind as the agent ran (LIFE-24, LIFE-25, SET-16).
        let settings = launch::read_settings()?;
        let yolo = settings.yolo;
        let details = blocking_in_place(|| self.records.store().launch_details(&id))
            .map_err(ErrorBody::internal)?;
        let last_command = blocking_in_place(|| self.records.store().launch_command(&id))
            .map_err(ErrorBody::internal)?;
        let options = details.options.ok_or_else(|| {
            ErrorBody::internal(format!("The saved launch options for {id} are unavailable"))
        })?;
        let entry = launch::resume_entry(&settings, cli, &info.cli, &args.env)?;
        let want = ProgramRequest {
            entry: &entry,
            options,
            env: &args.env,
            from_login_shell: args.from_login_shell,
            folder: &info.cwd,
        };
        let command = blocking_in_place(|| want.command())?;
        // START-68: the CLI may be another version than the one the agent ran.
        let program = self.runtime.resolve(want, command, None)?;
        let slot = self
            .startup_slots
            .acquire(false, args.wait, self.records.lifecycle())
            .await?;
        let (creator, creator_name) = self.recorded_creator(&info);
        let instructions = self.run_instructions(
            &id,
            &info.cwd,
            yolo,
            details.source,
            creator.as_ref(),
            creator_name.as_deref(),
        )?;
        let launch = LaunchRequest {
            run: RunRequest {
                program,
                origin: LaunchOrigin::Person,
                unattended: args.unattended,
                yolo,
                session: info.session.as_deref(),
                notes: Vec::new(),
                instructions,
            },
            size: Size {
                cols: args.cols,
                rows: args.rows,
            },
            colors: args.colors,
            slot: StartSlot::new(slot),
        };
        let started = drained.resume(launch, last_command.as_deref()).await?;
        gate_for_test("before-restart-commit");
        let (store, committed) = (self.records.store().clone(), id.clone());
        let started_at = facade_base::time::iso_now();
        let run = started.facts();
        let (process, digest) = (run.process.clone(), run.credential_digest);
        let launch_command = run.launch_command.clone();
        api::blocking(move || {
            store.record_restart(
                &committed,
                &process,
                yolo,
                Some(&started_at),
                digest.as_ref(),
                launch_command.as_deref(),
            )
        })
        .await?;
        agent.set_yolo(yolo);
        let installed = started.install().await?;
        let status = installed.status().clone();
        let events = self.records.list([], None, || installed.mark_listed());
        self.follow_run(agent.clone(), events, false);
        Ok(agent.info_at(&status))
    }
}

/// The environment a saved session resumes with, for `launch_context`, and whether that takes this
/// machine's login environment instead: a resume from another machine brings none of its own, so
/// a program missing from the login shell's PATH gets the same advice as a start there.
fn resume_environment(
    forwarded: bool,
    env: &BTreeMap<String, String>,
) -> (BTreeMap<String, String>, bool) {
    let given = if forwarded {
        BTreeMap::new()
    } else {
        env.clone()
    };
    let from_login_shell = given.is_empty();
    (given, from_login_shell)
}

fn session_selector<'a>(
    input: &'a str,
    agent: &Result<AgentRef, ErrorBody>,
) -> Option<(Option<&'a str>, String)> {
    if let Some((cli, id)) = input.rsplit_once(':')
        && !cli.is_empty()
        && catalog().canonical_session_id(id).as_deref() == Some(id)
    {
        return Some((Some(cli), id.to_owned()));
    }
    if !agent
        .as_ref()
        .is_err_and(|error| error.data.reason == Reason::NotFound)
    {
        return None;
    }
    unqualified_session_id(input).map(|id| (None, id))
}

fn unqualified_session_id(input: &str) -> Option<String> {
    catalog().canonical_session_id(input).or_else(|| {
        (input.len() == 8 && is_session_id(input)).then(|| {
            if input.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                input.to_ascii_lowercase()
            } else {
                input.to_owned()
            }
        })
    })
}

/// The unique (rule, session ID) for each literal prefix. `None` records a collision.
type SavedSessionPrefixes<'a> = HashMap<&'a str, Option<(&'a str, &'a str)>>;

fn saved_session_prefixes(sessions: &[(String, ResumeCandidate)]) -> SavedSessionPrefixes<'_> {
    let mut prefixes = HashMap::with_capacity(sessions.len());
    for (rule, item) in sessions {
        let session = item.listed.session.as_str();
        if let Some(prefix) = session.get(..8) {
            let identity = Some((rule.as_str(), session));
            prefixes
                .entry(prefix)
                .and_modify(|unique| {
                    if *unique != identity {
                        *unique = None;
                    }
                })
                .or_insert(identity);
        }
    }
    prefixes
}

fn saved_session_selector(session: &str, prefixes: &SavedSessionPrefixes<'_>) -> String {
    // An eight-byte query matches literal leading bytes. A normalization that changes the
    // candidate's own prefix would make the short reference point away from this session.
    if let Some(prefix) = session.get(..8)
        && prefixes.get(prefix).is_some_and(Option::is_some)
        && let Some(query) = unqualified_session_id(prefix)
        && query == prefix
    {
        return query;
    }
    session.to_owned()
}

fn matching_sessions<'a>(
    sessions: &'a [(String, ResumeCandidate)],
    query: &'a str,
    allow_prefix: bool,
) -> impl Iterator<Item = &'a (String, ResumeCandidate)> {
    let mut matched = BTreeSet::new();
    sessions.iter().filter(move |(rule, item)| {
        let session = item.listed.session.as_str();
        (session == query || (allow_prefix && matches_session(session, query)))
            && matched.insert((rule.as_str(), session))
    })
}

fn matches_session(session: &str, query: &str) -> bool {
    session == query || (query.len() == 8 && session.starts_with(query))
}

fn several_sessions(input: &str) -> ErrorBody {
    let message = format!("More than one saved session matches {input:?}.");
    ErrorBody::new(Reason::AmbiguousReference, message)
}

fn agent_and_session(input: &str) -> ErrorBody {
    let message = format!("An agent and a saved session both match {input:?}.");
    ErrorBody::new(Reason::AmbiguousReference, message)
}

fn session_match(candidate: &ResumeCandidate) -> SessionMatch {
    SessionMatch {
        id: candidate.listed.session.clone(),
        cli: candidate.listed.cli.clone(),
        title: candidate.listed.title.clone(),
    }
}

fn sort_newest_first(candidates: &mut [ResumeCandidate]) {
    candidates.sort_by(|a, b| {
        let newest = b.listed.at.cmp(&a.listed.at);
        newest.then_with(|| a.address.cmp(&b.address))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_session_prefixes_match_the_previous_lookup_for_each_row() {
        let candidate = |rule: &str, entry: &str, session: &str| {
            (
                rule.to_owned(),
                ResumeCandidate {
                    address: format!("{entry}:{session}"),
                    listed: wire::ResumeCandidate {
                        target: wire::ResumeTarget::Session {
                            machine_id: String::new(),
                            cli: entry.to_owned(),
                            session: session.to_owned(),
                            folder: String::new(),
                        },
                        cli: entry.to_owned(),
                        folder: String::new(),
                        machine_id: String::new(),
                        session: session.to_owned(),
                        session_selector: None,
                        agent: None,
                        name: None,
                        stopped: false,
                        title: None,
                        session_name: None,
                        at: None,
                    },
                },
            )
        };
        let mut sessions: Vec<_> = (0..500)
            .map(|n| {
                candidate(
                    "claude",
                    "claude",
                    &format!("{n:08x}-0000-4000-8000-000000000000"),
                )
            })
            .collect();
        for (rule, entry, id) in [
            ("claude", "claude", "decafbad-0000-4000-8000-000000000000"),
            (
                "claude",
                "work-claude",
                "decafbad-0000-4000-8000-000000000000",
            ),
            ("claude", "claude", "cab005e0-0000-4000-8000-000000000000"),
            ("codex", "codex", "cab005e0-0000-4000-8000-000000000000"),
            ("claude", "claude", "c0ffee00-0000-4000-8000-000000000000"),
            ("claude", "claude", "c0ffee00-0000-4000-8000-000000000001"),
            ("claude", "claude", "CAFEBABE-0000-4000-8000-000000000000"),
            ("claude", "claude", "cafebabe-0000-4000-8000-000000000001"),
            ("opencode", "opencode", "ses_Ab12left"),
            ("opencode", "opencode", "ses_ab12right"),
            ("opencode", "opencode", "ses_same"),
            ("opencode", "opencode", "ses_samelong"),
            ("opencode", "opencode", "ses_a"),
            ("devin", "devin", "tiny-sparrow"),
            ("claude", "claude", "abcdefgé-rest"),
            ("claude", "claude", "invalid?prefix"),
        ] {
            sessions.push(candidate(rule, entry, id));
        }

        let prefixes = saved_session_prefixes(&sessions);
        for (rule, item) in &sessions {
            let session = &item.listed.session;
            let expected = session
                .get(..8)
                .filter(|prefix| {
                    let Some(query) = unqualified_session_id(prefix) else {
                        return false;
                    };
                    let mut matches = matching_sessions(&sessions, &query, true);
                    matches.next().is_some_and(|(matched_rule, matched)| {
                        matched_rule == rule && matched.listed.session == *session
                    }) && matches.next().is_none()
                })
                .unwrap_or(session);
            assert_eq!(
                saved_session_selector(session, &prefixes),
                expected,
                "{}",
                item.address
            );
        }
    }

    /// A resume from another machine, or one that brings no environment, takes this machine's
    /// login environment and says so, as a start does; one with its own environment keeps it.
    #[test]
    fn a_resume_without_an_environment_of_its_own_reads_the_login_shell() {
        let env = BTreeMap::from([("PATH".to_string(), "/opt/bin".to_string())]);
        assert_eq!(resume_environment(true, &env), (BTreeMap::new(), true));
        assert_eq!(
            resume_environment(false, &BTreeMap::new()),
            (BTreeMap::new(), true)
        );
        assert_eq!(resume_environment(false, &env), (env.clone(), false));
    }
}
