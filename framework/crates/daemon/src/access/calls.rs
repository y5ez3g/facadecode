//! Daemon operations after the server has authenticated the caller.

use std::sync::Arc;
use std::time::{Duration, Instant};

use facade_base::api_v1::daemon::Caller;
use facade_base::api_v1::{self, Operation, daemon as wire};
use facade_base::key_input::MAX_INPUT_BYTES;
use facade_base::model::agent::AgentCreator;
use facade_base::model::agent::AgentLabel;
use facade_base::model::agent::AgentStopper;
use facade_base::model::agent::CreatorKind;
use facade_base::model::agent::Stopper;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::message::Sender;
use facade_base::model::terminal::DEFAULT_SCREEN_LINES;
use facade_base::model::terminal::MAX_SCREEN_LINES;
use facade_base::model::terminal::TerminalColors;
use facade_base::model::terminal::display_name;
use facade_base::model::terminal::{InputInfo, InputState, ScreenBuffer};
use facade_base::ssh::RemoteStart;
use facade_base::task::blocking_in_place;
use facade_base::{model::agent::AgentRef, model::machine::MachineQueryStatus};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::access::Access;
use crate::access::server::{self, CallStatus, Client, Watch, WatchChange, WhenFull};
use crate::bus::{NoticeArgs, SendControl};
use crate::network::{
    CallContext, CallProgress, Forwarded, LIST_DEADLINE, OperationTarget, Query, StopNotice,
    TargetReply, TargetRequest, machine_query_result, machine_selector, require_person,
    sender_from,
};
use crate::records::api::{Cancel, decode_value};
use crate::records::{AgentHandle, Work, api};
use facade_kernel::runtime::{InputWait, Typing};

const INSPECT_TIMEOUT: Duration = Duration::from_secs(10);

struct CallControl {
    send: SendControl,
    progress: Option<CallProgress>,
}

/// Results shared by the ordinary API and the MCP tools. Other operations already produce their
/// protocol response, and a remote response can carry fields this build does not know yet.
pub(super) enum CallResult {
    Listed(wire::AgentListResult),
    Started(Box<wire::StartResult>),
    Stopped(wire::BatchStopResult),
    Inspected(Box<wire::InspectResult>, TerminalColors),
    Screen(wire::ScreenText),
    Typed(wire::TypeResult),
    Sent(Box<wire::SendResult>),
    Machines(wire::MachineListResult),
    Wire(Value),
}

impl CallResult {
    fn serialized(result: impl Serialize) -> Self {
        Self::Wire(api::value_of(result))
    }

    fn into_wire(self) -> Value {
        match self {
            Self::Listed(result) => api::value_of(result),
            Self::Started(result) => api::value_of(result),
            Self::Stopped(result) => api::value_of(result),
            Self::Inspected(result, _) => api::value_of(result),
            Self::Screen(result) => api::value_of(result),
            Self::Typed(result) => api::value_of(result),
            Self::Sent(result) => api::value_of(result),
            Self::Machines(result) => api::value_of(result),
            Self::Wire(result) => result,
        }
    }
}

enum AgentAction {
    Inspect,
    Remove,
    Screen(Option<u16>),
    Type(wire::TerminalInput, Option<Instant>),
    Rename(String),
}

impl AgentAction {
    fn operation(&self) -> (&'static str, OperationTarget) {
        match self {
            Self::Inspect => (wire::AgentInspect::NAME, OperationTarget::Inspect),
            Self::Remove => (wire::AgentRemove::NAME, OperationTarget::Remove),
            Self::Screen(_) => (wire::AgentScreen::NAME, OperationTarget::ReadScreen),
            Self::Type(..) => (wire::AgentType::NAME, OperationTarget::Type),
            Self::Rename(_) => (wire::AgentRename::NAME, OperationTarget::Rename),
        }
    }

    fn call(self, reference: &AgentRef) -> api_v1::CallParams {
        let target = wire::AgentTarget::Reference(api::wire_ref(reference));
        match self {
            Self::Inspect => api::call::<wire::AgentInspect>(wire::AgentTargetArgs { target }),
            Self::Remove => api::call::<wire::AgentRemove>(wire::AgentTargetArgs { target }),
            Self::Screen(lines) => {
                api::call::<wire::AgentScreen>(wire::ScreenArgs { target, lines })
            }
            Self::Type(input, _) => {
                api::call::<wire::AgentType>(wire::AgentTypeArgs { target, input })
            }
            Self::Rename(name) => api::call::<wire::AgentRename>(wire::RenameArgs { target, name }),
        }
    }
}

impl Access {
    pub(super) async fn run_api_call(
        self: &Arc<Self>,
        caller: &Caller,
        call: wire::DaemonCall,
        when_full: WhenFull,
        cancel: Cancel,
        incoming: Option<Forwarded>,
        status: CallStatus,
    ) -> Result<Value, api_v1::ErrorBody> {
        self.call_reporting(
            caller,
            call,
            when_full,
            cancel,
            incoming,
            CallControl {
                send: SendControl {
                    arrived: status.send_arrived,
                    ..SendControl::default()
                },
                progress: status.progress,
            },
        )
        .await
        .map(CallResult::into_wire)
    }

    pub(super) fn call_with_result<'a>(
        self: &'a Arc<Self>,
        caller: &'a Caller,
        call: wire::DaemonCall,
        when_full: WhenFull,
        cancel: Cancel,
        send: SendControl,
        stop_accepted: Option<StopNotice>,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<CallResult, api_v1::ErrorBody>> + Send + 'a>>
    {
        self.call_reporting(
            caller,
            call,
            when_full,
            cancel,
            None,
            CallControl {
                send,
                progress: stop_accepted.map(CallProgress::StopAccepted),
            },
        )
    }

    fn call_reporting<'a>(
        self: &'a Arc<Self>,
        caller: &'a Caller,
        call: wire::DaemonCall,
        when_full: WhenFull,
        cancel: Cancel,
        incoming: Option<Forwarded>,
        control: CallControl,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<CallResult, api_v1::ErrorBody>> + Send + 'a>>
    {
        let CallControl { send, progress } = control;
        if let wire::DaemonCall::AgentSend(args) = call {
            return Box::pin(async move {
                let Some(_active) = self.records.lifecycle().begin(Work::Send) else {
                    return Err(api::error(
                        "unavailable",
                        "Facade Framework is shutting down",
                    ));
                };
                self.bus
                    .send(caller, args, incoming, cancel, send)
                    .await
                    .map(|result| CallResult::Sent(Box::new(result)))
                    .map_err(api::project_error)
            });
        }
        Box::pin(async move {
            let Some(_active) = self.records.lifecycle().begin(Work::Call) else {
                return Err(api::error(
                    "unavailable",
                    "Facade Framework is shutting down",
                ));
            };
            if let wire::DaemonCall::DaemonUpgrade(args) = call {
                if incoming.is_some() || !matches!(caller, Caller::Terminal { .. }) {
                    return Err(api::error(
                        "refused",
                        "Only a local terminal can upgrade the daemon",
                    ));
                }
                return self
                    .records
                    .lifecycle()
                    .take_over(args, self.control.clone())
                    .await
                    .map(CallResult::serialized);
            }
            if let wire::DaemonCall::MachineRemove(args) = call {
                require_person(caller).map_err(api::project_error)?;
                // SEC-36, SEC-37: with a scope the result says what became of each side.
                if let Some(scope) = args.scope {
                    return self
                        .network
                        .remove_machine_with_scope(args, scope)
                        .await
                        .map(CallResult::serialized)
                        .map_err(api::project_error);
                }
                let (removed, authorization) = self
                    .network
                    .remove_machine(args, false)
                    .await
                    .map_err(api::project_error)?;
                let message = match authorization.status {
                    wire::RemovalStatus::RequiresAdministrator => format!(
                        "Could not revoke SSH authorization. Run 'facade machine remove --bidirectional {}' in an Administrator terminal.",
                        removed.machine_id
                    ),
                    wire::RemovalStatus::Failed => {
                        let name =
                            display_name(removed.name.as_deref().unwrap_or(&removed.machine_id));
                        format!("Could not revoke SSH authorization for {name} on this machine")
                    }
                    _ => return Ok(CallResult::serialized(removed)),
                };
                let mut error = api::error("unavailable", message);
                // SEC-36, DAPI-38: only the local person can receive the saved route receipt.
                if incoming.is_none() && caller.machine_id() == self.records.machine_id() {
                    error
                        .data
                        .details
                        .get_or_insert_default()
                        .insert("removed".into(), api::value_of(removed));
                }
                return Err(error);
            }
            let deadline = send.deadline.or_else(|| {
                incoming
                    .as_ref()
                    .and_then(|forward| forward.remaining)
                    .map(|left| Instant::now() + left)
            });
            let context = CallContext {
                cancel,
                deadline,
                incoming,
                progress,
            };
            self.dispatch_api_call(caller, call, when_full, context)
                .await
                .map_err(api::project_error)
        })
    }

    async fn dispatch_api_call(
        self: &Arc<Self>,
        caller: &Caller,
        call: wire::DaemonCall,
        when_full: WhenFull,
        context: CallContext,
    ) -> Result<CallResult, ErrorBody> {
        use wire::DaemonCall::*;
        let forwarded = context.incoming.is_some();
        match call {
            AgentList(args) => {
                let scope = args.scope.unwrap_or(wire::Scope::Reachable);
                // A caller with a deadline, such as list_agents, gets what answered by then.
                let until = context.deadline.map(tokio::time::Instant::from_std);
                let result = self
                    .network
                    .list_scoped_agents(caller, scope, until)
                    .await?;
                Ok(CallResult::Listed(result))
            }
            AgentStop(args) => {
                let result = self.control.stop(caller, args.selection, context).await?;
                Ok(CallResult::Stopped(result))
            }
            AgentResumeList(args) => self
                .control
                .resume_candidates(caller, args, forwarded)
                .await
                .map(CallResult::serialized),
            AgentResume(args) => self
                .control
                .resume(caller, args, context)
                .await
                .map(CallResult::serialized),
            AgentStart(args) => {
                if forwarded && matches!(args.scope, Some(wire::SingleMachineScope::Machine { .. }))
                {
                    return Err(ErrorBody::invalid_argument(
                        "A forwarded start needs local scope",
                    ));
                }
                self.control
                    .start(caller, args, context)
                    .await
                    .map(|result| CallResult::Started(Box::new(result)))
            }
            AgentSend(_) => unreachable!("sends own their wait before general dispatch"),
            AgentInspect(args) => {
                self.agent_operation(
                    caller,
                    AgentAction::Inspect,
                    args.target,
                    when_full,
                    context,
                )
                .await
            }
            AgentRemove(args) => {
                self.agent_operation(caller, AgentAction::Remove, args.target, when_full, context)
                    .await
            }
            AgentRename(args) => {
                self.agent_operation(
                    caller,
                    AgentAction::Rename(args.name),
                    args.target,
                    when_full,
                    context,
                )
                .await
            }
            AgentScreen(args) => {
                self.agent_operation(
                    caller,
                    AgentAction::Screen(args.lines),
                    args.target,
                    when_full,
                    context,
                )
                .await
            }
            AgentType(args) => {
                self.agent_operation(
                    caller,
                    AgentAction::Type(args.input, context.deadline),
                    args.target,
                    when_full,
                    context,
                )
                .await
            }
            CliList(args) => self
                .cli_list_request(caller, args, forwarded)
                .await
                .map(CallResult::Wire),
            LocationList(args) => self
                .location_request(caller, args, forwarded)
                .await
                .map(CallResult::Wire),
            DaemonStatus(args) => self
                .status_request(caller, args, forwarded)
                .await
                .map(CallResult::Wire),
            MachineList(_) => {
                let disclose = matches!(caller, Caller::Terminal { .. } | Caller::Ide { .. })
                    && caller.machine_id() == self.records.machine_id();
                let machines: Vec<_> = self
                    .network
                    .machine_roster(disclose)?
                    .into_iter()
                    .map(|machine| api::project_machine(machine, disclose))
                    .collect();
                Ok(CallResult::Machines(wire::MachineListResult { machines }))
            }
            MachineRename(args) => {
                require_person(caller)?;
                if !forwarded {
                    let target = self
                        .network
                        .select_machine(machine_selector(&args.machine)?)?;
                    if target.machine_id != self.records.machine_id() {
                        self.network
                            .open_route(&target.machine_id, caller, RemoteStart::WakeOnly)
                            .await?;
                        return self
                            .network
                            .call::<wire::MachineRename>(&target.machine_id, caller, args, None)
                            .await
                            .map(CallResult::Wire);
                    }
                }
                Ok(CallResult::serialized(
                    self.network.rename_local_machine(args.name).await?,
                ))
            }
            DaemonLog(args) => {
                require_person(caller)?;
                let lines = args.lines.unwrap_or(crate::records::MAX_LOG_LINES);
                Ok(CallResult::serialized(wire::LogResult {
                    lines: blocking_in_place(|| crate::records::last_lines(lines))?,
                }))
            }
            InternalAgentRecords(args) if forwarded => Ok(CallResult::serialized(
                self.network.local_agent_records(caller, args.active)?,
            )),
            InternalResumeRecords(_) if forwarded => {
                require_person(caller)?;
                Ok(CallResult::serialized(self.control.resume_records().await?))
            }
            InternalAttachResize(args) if forwarded => {
                self.resize_forwarded_viewer(caller, args).await?;
                Ok(CallResult::serialized(api_v1::EmptyResult {}))
            }
            InternalDeliverStartResult(args) if forwarded => {
                self.bus
                    .accept_start_result(
                        caller,
                        args,
                        context.incoming.and_then(|call| call.remaining),
                    )
                    .await?;
                Ok(CallResult::serialized(api_v1::EmptyResult {}))
            }
            InternalDeliverWaitNotice(args) if forwarded => {
                self.bus
                    .deliver_notice(
                        caller,
                        NoticeArgs::Waiting(args),
                        context.incoming.and_then(|call| call.remaining),
                    )
                    .await?;
                Ok(CallResult::serialized(api_v1::EmptyResult {}))
            }
            InternalDeliverNotice(args) if forwarded => {
                self.bus
                    .deliver_notice(
                        caller,
                        NoticeArgs::Event(args),
                        context.incoming.and_then(|call| call.remaining),
                    )
                    .await?;
                Ok(CallResult::serialized(api_v1::EmptyResult {}))
            }
            InternalCommandReply(args) if forwarded => {
                self.bus.accept_command_reply(caller, args)?;
                Ok(CallResult::serialized(api_v1::EmptyResult {}))
            }
            _ => Err(ErrorBody::refused(
                "The operation is unavailable on this connection",
            )),
        }
    }

    async fn agent_operation(
        self: &Arc<Self>,
        caller: &Caller,
        action: AgentAction,
        target: wire::AgentTarget,
        when_full: WhenFull,
        context: CallContext,
    ) -> Result<CallResult, ErrorBody> {
        let CallContext {
            cancel, incoming, ..
        } = context;
        let (operation, capability) = action.operation();
        let sequence = matches!(
            action,
            AgentAction::Type(wire::TerminalInput::Sequence { .. }, _)
        );
        let reference = if incoming.is_some() {
            match target {
                wire::AgentTarget::Reference(reference)
                    if reference.machine_id == self.records.machine_id() =>
                {
                    api::agent_ref(reference)
                }
                _ => {
                    return Err(ErrorBody::invalid_argument(
                        "A forwarded operation needs the exact local agent reference",
                    ));
                }
            }
        } else {
            self.network
                .addressed_agent(caller, target, capability)
                .await?
        };
        if reference.machine_id != self.records.machine_id() {
            self.network
                .open_route(&reference.machine_id, caller, RemoteStart::WakeOnly)
                .await?;
            let deadline = match &action {
                AgentAction::Type(_, deadline) => *deadline,
                _ => None,
            };
            api::effect_time_left(deadline)?;
            let name = sender_from(caller, self.records.caller_name(caller)).from_name;
            let result = self
                .network
                .forward(
                    &reference.machine_id,
                    api::forward(caller, action.call(&reference), name),
                    deadline.map(tokio::time::Instant::from_std),
                    None,
                )
                .await
                .map_err(|mut error| {
                    if sequence && error.data.reason == Reason::PartialInput {
                        error
                            .data
                            .agents
                            .retain(|label| label.reference == reference);
                    }
                    error
                })?;
            return self
                .project_remote_response(operation, &reference, result)
                .map(CallResult::Wire);
        }
        let agent = self.network.local_target(caller, &reference, capability)?;
        let address = self.network.agent_address(&reference)?;
        let result: Result<CallResult, ErrorBody> = async {
            let result = match action {
                AgentAction::Inspect => self.inspect(&agent, caller).await?,
                AgentAction::Remove => {
                    self.control.remove(&agent, caller).await?;
                    CallResult::serialized(wire::RemoveResult {
                        reference: api::wire_ref(&reference),
                        address,
                    })
                }
                AgentAction::Screen(lines) => {
                    CallResult::Screen(read_screen_of(&agent, lines, address).await?)
                }
                AgentAction::Type(input, deadline) => {
                    let label = if matches!(input, wire::TerminalInput::Raw { .. }) {
                        None
                    } else {
                        Some(self.network.agent_label(&agent)?)
                    };
                    let from_name = incoming
                        .and_then(|call| call.from_name)
                        .or_else(|| self.records.caller_name(caller));
                    self.type_into_agent(
                        &agent,
                        input,
                        sender_from(caller, from_name),
                        when_full,
                        cancel,
                        deadline,
                    )
                    .await?;
                    CallResult::Typed(wire::TypeResult {
                        agent: label.map(api::wire_label),
                    })
                }
                AgentAction::Rename(name) => {
                    let (renamed, previous_name) = self.control.rename(&agent, &name).await?;
                    CallResult::serialized(wire::RenameResult {
                        agent: self.network.public_agent(renamed)?,
                        previous_name: Some(previous_name),
                    })
                }
            };
            Ok(result)
        }
        .await;
        result.map_err(|error| {
            if error.data.reason == Reason::PartialInput && !sequence {
                return error;
            }
            self.network.with_agent_error(&agent, error)
        })
    }

    fn project_remote_response(
        &self,
        operation: &str,
        reference: &AgentRef,
        mut response: Value,
    ) -> Result<Value, ErrorBody> {
        if operation == wire::AgentScreen::NAME {
            let mut screen: wire::ScreenText = decode_value(response)?;
            if api::agent_ref(screen.reference.clone()) != *reference {
                return Err(ErrorBody::refused("The machine reported a different agent"));
            }
            screen.address = self.network.agent_address(reference)?;
            return Ok(api::value_of(screen));
        }
        if operation == wire::AgentRemove::NAME {
            response["address"] = api::value_of(self.network.agent_address(reference)?);
        }
        if matches!(
            operation,
            wire::AgentInspect::NAME | wire::AgentRename::NAME
        ) {
            response["agent"]["address"] = api::value_of(self.network.agent_address(reference)?);
        }
        if operation == wire::AgentInspect::NAME && response["started_by"]["kind"] == "agent" {
            let info: wire::AgentInfo = decode_value(response["agent"].clone())?;
            if let Some(creator) = info.creator {
                response["started_by"]["address"] =
                    api::value_of(self.network.agent_address(&api::agent_ref(creator))?);
            }
        }
        // LIFE-15: the stopping agent's address in this machine's view, as for its creator.
        if operation == wire::AgentInspect::NAME && response["stopped_by"]["kind"] == "agent" {
            let info: wire::AgentInfo = decode_value(response["agent"].clone())?;
            if let Some(stopper) = info
                .state_detail
                .and_then(|detail| detail.stopped_by)
                .and_then(|stopper| stopper.agent_ref())
            {
                response["stopped_by"]["address"] =
                    api::value_of(self.network.agent_address(&stopper)?);
            }
        }
        if operation == wire::AgentType::NAME
            && let Some(agent) = response.get_mut("agent").filter(|agent| !agent.is_null())
        {
            let mut label: AgentLabel = decode_value(agent.take())?;
            self.project_agent_label(reference, &mut label)?;
            *agent = api::value_of(api::wire_label(label));
        }
        Ok(response)
    }

    fn project_agent_label(
        &self,
        reference: &AgentRef,
        label: &mut AgentLabel,
    ) -> Result<(), ErrorBody> {
        if label.reference != *reference {
            return Err(ErrorBody::refused("The machine reported a different agent"));
        }
        label.address = self.network.agent_address(reference)?;
        Ok(())
    }

    fn started_by(&self, agent: &wire::AgentInfo) -> Result<Option<AgentCreator>, ErrorBody> {
        Ok(match agent.creator_kind {
            Some(CreatorKind::Agent) => agent
                .creator
                .as_ref()
                .map(|creator| {
                    self.network
                        .agent_address(&api::agent_ref(creator.clone()))
                        .map(|address| AgentCreator::Agent { address })
                })
                .transpose()?,
            Some(CreatorKind::CommandLine) => Some(AgentCreator::CommandLine),
            Some(CreatorKind::VsCode) => Some(AgentCreator::VsCode),
            None => None,
        })
    }

    /// LIFE-15: who asked for the stop that ended `agent`, with an agent's address in this machine's
    /// view.
    fn stopped_by(&self, agent: &wire::AgentInfo) -> Result<Option<AgentStopper>, ErrorBody> {
        let stopper = agent
            .state_detail
            .as_ref()
            .and_then(|detail| detail.stopped_by.as_ref());
        Ok(match stopper {
            Some(Stopper::Agent {
                machine_id,
                agent_id,
            }) => Some(AgentStopper::Agent {
                address: self.network.agent_address(&AgentRef {
                    machine_id: machine_id.clone(),
                    agent_id: agent_id.clone(),
                })?,
            }),
            Some(Stopper::CommandLine) => Some(AgentStopper::CommandLine),
            Some(Stopper::VsCode) => Some(AgentStopper::VsCode),
            Some(Stopper::Unrecognized) | None => None,
        })
    }

    async fn inspect(
        self: &Arc<Self>,
        agent: &AgentHandle,
        caller: &Caller,
    ) -> Result<CallResult, ErrorBody> {
        if agent.is_guest() {
            let result = wire::InspectResult {
                agent: self.network.public_agent(agent.info())?,
                started_by: None,
                stopped_by: None,
                rule: None,
                input: InputInfo {
                    state: InputState::Unknown,
                    evidence: "The guest runs in its own terminal.".into(),
                },
                session_tracking: false,
                viewers: Vec::new(),
                attachments: Vec::new(),
                launch_command: None,
                launch_notes: Vec::new(),
                session_name: None,
            };
            return Ok(CallResult::Inspected(
                Box::new(result),
                TerminalColors::default(),
            ));
        }
        let runs = agent.runs()?;
        let facts = tokio::time::timeout(INSPECT_TIMEOUT, runs.inspect())
            .await
            .map_err(|_| {
                ErrorBody::new(
                    Reason::Unavailable,
                    "The agent did not respond to inspection",
                )
            })??;
        facade_base::test_points::gate_for_test("after-agent-inspection");
        // DAPI-13: where lists omit a run whose stop was accepted, it shows as stopped, by whoever
        // asked for the stop (LIFE-15). The record and its stop are read together after the agent
        // answered, as lists read them: a stop that settled meanwhile has written its exit. The
        // editor restores Pins from the actual record.
        let record = if matches!(caller, Caller::Ide { .. }) {
            agent.info_at(&facts.status)
        } else {
            agent.published()
        };
        // DAPI-17: the name the agent's record holds, for every caller.
        let mut info = self.network.public_agent(record)?;
        let session_name = info.session_name.clone();
        info.title = facts.status.title;
        let result = wire::InspectResult {
            started_by: self.started_by(&info)?,
            stopped_by: self.stopped_by(&info)?,
            agent: info,
            rule: agent.rule().map(str::to_owned),
            input: facts.input,
            session_tracking: facts.session_tracking,
            viewers: facts.viewers,
            attachments: facts.attachments,
            launch_command: facts.launch_command,
            launch_notes: runs.launch_notes().await,
            session_name,
        };
        Ok(CallResult::Inspected(Box::new(result), facts.colors))
    }

    async fn type_into_agent(
        &self,
        agent: &AgentHandle,
        input: wire::TerminalInput,
        sender: Sender,
        when_full: WhenFull,
        cancel: Cancel,
        deadline: Option<Instant>,
    ) -> Result<(), ErrorBody> {
        facade_base::test_points::gate_for_test("before-type-input");
        api::effect_time_left(deadline)?;
        let wait = match when_full {
            WhenFull::Refuse => InputWait::Refuse,
            WhenFull::Wait => cancel
                .into_watch()
                .map_or(InputWait::Wait, InputWait::UntilCancelled),
        };
        // As the published preflight counts it; the agent counts the bytes its terminal takes.
        let typing_bytes = input.typing_bytes();
        let typing = match input {
            wire::TerminalInput::Raw { raw } => {
                let keys = facade_base::base64::decode(&raw).map_err(|err| {
                    ErrorBody::invalid_argument(format!("raw is not base64: {err}"))
                })?;
                check_input_bytes(keys.len())?;
                return agent.runs()?.write_raw(keys, wait).await;
            }
            wire::TerminalInput::Text { text, enter } => Typing::text(text, enter, sender),
            wire::TerminalInput::Keys { keys } => Typing::keys(&keys),
            wire::TerminalInput::Sequence { steps } => Typing::sequence(steps),
        }?;
        typing_bytes.map_or(Ok(()), check_input_bytes)?;
        let typing = typing.starting_by(deadline.map(tokio::time::Instant::from_std));
        agent.runs()?.type_in(typing, wait).await
    }

    /// The machine to pass a call on to, taken out of its `scope`. None if this machine answers it,
    /// as it does every call another machine forwarded.
    fn other_machine(
        &self,
        scope: &mut Option<wire::SingleMachineScope>,
        forwarded: bool,
    ) -> Result<Option<String>, ErrorBody> {
        if forwarded {
            return Ok(None);
        }
        let machine = api::single_machine(scope.take());
        let id = self.network.machine_for(machine.as_deref())?;
        Ok(id.filter(|id| id != self.records.machine_id()))
    }

    async fn cli_list_request(
        &self,
        caller: &Caller,
        mut args: wire::CliListArgs,
        forwarded: bool,
    ) -> Result<Value, ErrorBody> {
        if let Some(id) = self.other_machine(&mut args.scope, forwarded)? {
            self.network
                .open_route(&id, caller, RemoteStart::WakeOnly)
                .await?;
            args.env = None;
            // Once the route is open, a person's listing waits LIST_DEADLINE, as a query waits
            // for each machine's records. A peer that went silent leaves its session open until
            // the transport gives up, which can take minutes on the end that did not dial.
            let wait = Query::Clis.wakes(caller).then_some(LIST_DEADLINE);
            return self
                .network
                .call::<wire::CliList>(&id, caller, args, wait)
                .await;
        }
        Ok(api::value_of(
            self.control
                .list_clis(args.folder, args.env.unwrap_or_default())
                .await?,
        ))
    }

    async fn location_request(
        &self,
        caller: &Caller,
        mut args: wire::LocationListArgs,
        forwarded: bool,
    ) -> Result<Value, ErrorBody> {
        if let Some(id) = self.other_machine(&mut args.scope, forwarded)? {
            self.network
                .open_route(&id, caller, RemoteStart::WakeOnly)
                .await?;
            return self
                .network
                .call::<wire::LocationList>(&id, caller, args, None)
                .await;
        }
        let locations = self.control.list_locations(args.folders).await?;
        Ok(api::value_of(wire::LocationListResult { locations }))
    }

    async fn status_request(
        &self,
        caller: &Caller,
        mut args: wire::StatusArgs,
        forwarded: bool,
    ) -> Result<Value, ErrorBody> {
        require_person(caller)?;
        if let Some(id) = self.other_machine(&mut args.scope, forwarded)? {
            self.network
                .open_route(&id, caller, RemoteStart::WakeOnly)
                .await?;
            return self
                .network
                .call::<wire::DaemonStatus>(&id, caller, wire::StatusArgs::default(), None)
                .await;
        }
        Ok(api::value_of(wire::StatusResult {
            home: facade_base::paths::facade_home()
                .map_err(ErrorBody::internal)?
                .display()
                .to_string(),
            settings_file: {
                let file = facade_base::settings::settings_file().map_err(ErrorBody::internal)?;
                // Whoever opens the file it names finds the settings Facade Framework writes.
                facade_base::settings::create_missing(&file);
                file.display().to_string()
            },
            build: facade_base::build::id(),
            daemon_pid: std::process::id(),
            keeper_pid: self.control.keeper().map(|keeper| keeper.pid),
            agent_count: self.records.active_count() as u64,
            machines: if !forwarded && matches!(caller, Caller::Terminal { .. }) {
                // Lists what each machine can start, and names the ones that could not be reached.
                self.network
                    .query_machine_states(None, caller, Query::Status.wakes(caller), None)
                    .await?
                    .into_iter()
                    .map(|mut machine| {
                        if machine.state == facade_base::model::machine::MachineState::Online {
                            machine.status = MachineQueryStatus::Answered;
                        }
                        api::machine_query(machine)
                    })
                    .collect()
            } else {
                self.network
                    .public_machines()?
                    .into_iter()
                    .filter(|machine| machine.state == wire::MachineState::Online)
                    .map(|machine| {
                        api::machine_query(machine_query_result(
                            machine,
                            MachineQueryStatus::Answered,
                        ))
                    })
                    .collect()
            },
        }))
    }

    /// Handles a call or watch request from another machine and sends the response back.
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
                let viewer = server::next_viewer();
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
                            Some(Forwarded {
                                from_name: forward.from_name,
                                start_result: forward.start_result,
                                remaining: forward.time_left_ms.map(Duration::from_millis),
                                arrived,
                                deadline,
                            }),
                            CallStatus {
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

    /// Derives the caller from the local connection's accepted identity.
    pub(super) fn local_caller(&self, client: &Client) -> Result<wire::Caller, ErrorBody> {
        use wire::Caller;
        let machine_id = self.records.machine_id().to_owned();
        match client.kind {
            wire::ClientKind::Terminal => Ok(Caller::Terminal { machine_id }),
            wire::ClientKind::Ide => Ok(Caller::Ide { machine_id }),
            _ => Err(ErrorBody::refused("This connection has no verified caller")),
        }
    }
}

async fn read_screen_of(
    agent: &AgentHandle,
    lines: Option<u16>,
    address: String,
) -> Result<wire::ScreenText, ErrorBody> {
    let lines = lines.unwrap_or(DEFAULT_SCREEN_LINES);
    if !(1..=MAX_SCREEN_LINES).contains(&lines) {
        return Err(ErrorBody::invalid_argument(format!(
            "lines must be between 1 and {}",
            MAX_SCREEN_LINES
        )));
    }
    let (screen, status) = agent.runs()?.read_screen(lines as usize).await?;
    let info = agent.info_at(&status);
    let observed_at = info
        .exit
        .as_ref()
        .map_or_else(facade_base::time::iso_now, |exit| exit.at.clone());
    Ok(wire::ScreenText {
        reference: api::wire_ref(&info.reference()),
        address,
        name: Some(info.name),
        process: info.process,
        observed_at,
        buffer: if screen.alternate {
            ScreenBuffer::Alternate
        } else {
            ScreenBuffer::Normal
        },
        text: screen.text,
        line_count: screen.lines as u32,
        older_lines: screen.older,
        trimmed: screen.trimmed,
    })
}

/// Refuses an `agent.type` call of more `bytes` than one call may take.
fn check_input_bytes(bytes: usize) -> Result<(), ErrorBody> {
    if bytes > MAX_INPUT_BYTES {
        return Err(ErrorBody::new(
            Reason::CapacityExceeded,
            "Input is limited to 1 MiB per call",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use facade_base::test_support::TestFolder;
    use tokio::time::timeout;

    use super::*;
    use crate::test_support::{
        FIVE_SECONDS, MACHINE, access, add_earlier_start, control, pixel, repeated_start,
    };

    /// DAPI-28. A daemon that has decided to exit refuses a repeated start whose agent it would find.
    /// The client must not take this refusal as proof that no agent started.
    #[tokio::test]
    async fn a_repeated_start_is_unavailable_while_the_daemon_shuts_down() {
        let folder = TestFolder::new("repeated-start-exiting");
        let access = access(&folder);
        add_earlier_start(&access.records);
        let caller = Caller::Terminal {
            machine_id: MACHINE.into(),
        };
        let repeat = || {
            access.run_api_call(
                &caller,
                wire::DaemonCall::AgentStart(repeated_start(&folder)),
                WhenFull::Refuse,
                Cancel::default(),
                None,
                CallStatus::default(),
            )
        };
        let found: wire::StartResult = serde_json::from_value(repeat().await.unwrap()).unwrap();
        assert!(found.repeated);
        assert_eq!(found.agent.reference.agent_id, "a1");

        access.records.lifecycle().decide_to_exit();
        let refused = repeat().await.unwrap_err();
        assert_eq!(refused.message, "Facade Framework is shutting down");
        assert_eq!(refused.data.reason, "unavailable");
    }

    /// `older_lines` means more lines are available above the ones returned. Only `trimmed`
    /// indicates that the screen has discarded rows.
    #[tokio::test]
    async fn term_11_lines_above_the_ones_read_are_not_lines_lost() {
        let folder = TestFolder::new("lines-above-none-lost");
        let control = control(&folder).await;
        let (agent, mut cli) = pixel(&control, None, false).await;
        // Write enough lines to scroll past the terminal's 24 rows without filling the scrollback
        // buffer.
        let lines: Vec<_> = (1..=40).map(|line| format!("line {line}")).collect();
        let output = format!("\x1b[2J\x1b[H{}", lines.join("\r\n"));
        cli.write_output(output.as_bytes()).unwrap();
        let read = timeout(FIVE_SECONDS, async {
            loop {
                let read = read_screen_of(&agent, Some(4), String::new());
                let read = read.await.unwrap();
                if read.text.ends_with("line 40") {
                    break read;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the screen shows the CLI's last line");
        assert_eq!(read.text, lines[36..].join("\n"));
        assert_eq!(
            (read.line_count, read.older_lines, read.trimmed),
            (4, true, false)
        );
    }
}
