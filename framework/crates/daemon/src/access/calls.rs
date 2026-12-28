//! Daemon operations after the server has authenticated the caller.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use facade_base::api_v1::daemon::Caller;
use facade_base::api_v1::{self, ApiVersion, Operation, daemon as wire};
use facade_base::key_input::MAX_INPUT_BYTES;
use facade_base::model::agent::AgentCreator;
use facade_base::model::agent::AgentKind;
use facade_base::model::agent::AgentLabel;
use facade_base::model::agent::AgentState;
use facade_base::model::agent::AgentStopper;
use facade_base::model::agent::CreatorKind;
use facade_base::model::agent::ManagedAgent;
use facade_base::model::agent::Stopper;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::machine::location_id;
use facade_base::model::message::StartOutcome;
use facade_base::model::message::{Message, Sender, sender_role_label};
use facade_base::model::terminal::DEFAULT_SCREEN_LINES;
use facade_base::model::terminal::MAX_SCREEN_LINES;
use facade_base::model::terminal::TerminalColors;
use facade_base::model::terminal::display_name;
use facade_base::process::ProcessState;
use facade_base::sockets::{ServerReader, ServerWriter};
use facade_base::task::blocking_in_place;
use facade_base::{model::agent::AgentRef, model::machine::MachineQueryStatus};
use facade_base::{
    model::agent::ManagedAgentState,
    model::terminal::{InputInfo, InputState, ScreenBuffer},
};
use facade_kernel::interface::launch::LaunchOrigin;
use serde::Serialize;
use serde_json::Value;
use tokio::io::BufReader;
use tokio::sync::watch;

use crate::access::server::{self, CallStatus, Client, WhenFull};
use crate::bus::delivery::SendControl;
use crate::control::start::StartOrigin;
use crate::control::startup_slots::{StartupNotice, StartupWait};
use crate::network::directory::{
    LIST_DEADLINE, Query, machine_query_result, machine_selector, require_person,
};
use crate::network::lookup::{self, LookupCandidate, OperationTarget, Reach};
use crate::network::machines::{AgentAddresses, MachineStream};
use crate::records::agents::AgentHandle;
use crate::records::api;
use crate::records::api::decode_value;
use crate::records::lifecycle::{Work, WorkGuard};
use crate::records::store::{CreationSource, LaunchDetails};
use crate::{Cancel, Daemon, effect_time_left};
use facade_kernel::runtime::{InputWait, Typing};

const INSPECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The committed launch details and machine selectors for one projection (DAPI-11, DAPI-17).
pub(crate) struct AgentProjection<'a> {
    daemon: &'a Daemon,
    launches: HashMap<String, LaunchDetails>,
    addresses: &'a mut AgentAddresses,
}

impl AgentProjection<'_> {
    pub(crate) fn take_launch(&mut self, info: &ManagedAgent) -> LaunchDetails {
        if info.machine_id == self.daemon.machine_id {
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
        Ok(self.daemon.agent_view(info, fields, address))
    }
}

pub(crate) struct Forwarded {
    pub(crate) from_name: Option<String>,
    pub(crate) start_result: Option<wire::MessageRef>,
    pub(crate) remaining: Option<Duration>,
    pub(crate) arrived: tokio::time::Instant,
    pub(crate) deadline: Option<tokio::time::Instant>,
}

struct CallRoute {
    incoming: Option<Forwarded>,
    deadline: Option<Instant>,
    progress: Option<CallProgress>,
}

struct CallControl {
    send: SendControl,
    progress: Option<CallProgress>,
}

pub(crate) type StopNotice = Box<dyn FnOnce(wire::BatchStopAccepted) + Send>;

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

/// Results shared by the ordinary API and the MCP tools. Other operations already produce their
/// protocol response, and a remote response can carry fields this build does not know yet.
pub(crate) enum CallResult {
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
        Self::Wire(value_of(result))
    }

    fn into_wire(self) -> Value {
        match self {
            Self::Listed(result) => value_of(result),
            Self::Started(result) => value_of(result),
            Self::Stopped(result) => value_of(result),
            Self::Inspected(result, _) => value_of(result),
            Self::Screen(result) => value_of(result),
            Self::Typed(result) => value_of(result),
            Self::Sent(result) => value_of(result),
            Self::Machines(result) => value_of(result),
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

impl server::Service for Daemon {
    type Hold = ();
    type Work = WorkGuard;
    type Machine = MachineStream;

    async fn machine_hello(
        self: &Arc<Self>,
        hello: wire::HelloParams,
        api_version: ApiVersion,
        _peer_pid: Option<u32>,
    ) -> Result<(wire::HelloResult, Self::Machine), api_v1::ErrorBody> {
        self.machine_hello_plan(hello, api_version)
    }

    async fn machine_connect(
        self: &Arc<Self>,
        client: &Client,
        args: wire::MachineConnectArgs,
    ) -> Result<(wire::MachineConnectResult, Self::Machine), api_v1::ErrorBody> {
        self.machine_connect_plan(client, args)
    }

    async fn serve_machine(
        self: &Arc<Self>,
        machine: Self::Machine,
        read: BufReader<ServerReader>,
        write: ServerWriter,
    ) -> anyhow::Result<()> {
        self.serve_machine_stream(machine, read, write).await
    }

    async fn hello(
        self: &Arc<Self>,
        hello: wire::HelloParams,
        api_version: ApiVersion,
        _peer_pid: Option<u32>,
    ) -> Result<(wire::HelloResult, Client, ()), api_v1::ErrorBody> {
        let result = wire::HelloResult {
            api_version,
            build: facade_base::build::id(),
            machine_id: self.machine_id.clone(),
            pid: std::process::id(),
            agent_count: self.active_count() as u64,
            keeper: self.runtime.keeper(),
            machine: None,
            topics: wire::topic_names(hello.kind),
            ops: wire::operation_names(hello.kind),
            // DAPI-8, STORE-16. Recovery paths are for the local Shell.
            project_restore_warnings: if hello.kind == wire::ClientKind::Terminal {
                self.runtime.project_restore_warnings()
            } else {
                Vec::new()
            },
        };
        let client = Client {
            kind: hello.kind,
            api_version,
        };
        Ok((result, client, ()))
    }

    async fn call(
        self: &Arc<Self>,
        client: &Client,
        call: wire::DaemonCall,
        when_full: WhenFull,
        cancel: Cancel,
        status: CallStatus,
    ) -> Result<Value, api_v1::ErrorBody> {
        let caller = self.local_caller(client).map_err(api::project_error)?;
        self.run_api_call(&caller, call, when_full, cancel, None, status)
            .await
    }

    async fn watch(
        self: &Arc<Self>,
        client: &Client,
        watch: wire::DaemonWatch,
        viewer: u64,
    ) -> Result<server::Watch, api_v1::ErrorBody> {
        let caller = self.local_caller(client).map_err(api::project_error)?;
        self.start_watch(&caller, watch, viewer, false)
            .await
            .map_err(api::project_error)
    }

    async fn watch_shell(
        self: &Arc<Self>,
        client: &Client,
        args: wire::AttachArgs,
        viewer: u64,
    ) -> Result<server::ShellWatch, api_v1::ErrorBody> {
        let caller = self.local_caller(client).map_err(api::project_error)?;
        self.start_shell_watch(&caller, args, viewer)
            .await
            .map_err(api::project_error)
    }

    async fn unwatch(self: &Arc<Self>, _client: &Client, _topic: &str, viewer: u64) {
        self.end_viewer(viewer).await;
    }

    async fn resize_viewer(
        self: &Arc<Self>,
        client: &Client,
        viewer: u64,
        size: api_v1::Size,
        colors: Option<wire::TerminalColors>,
    ) -> Result<(), api_v1::ErrorBody> {
        let Some(_active) = self.lifecycle.begin(Work::Call) else {
            return Err(api::error(
                "unavailable",
                "Facade Framework is shutting down",
            ));
        };
        let caller = self.local_caller(client).map_err(api::project_error)?;
        self.resize_active_viewer(&caller, viewer, size, colors)
            .await
            .map_err(api::project_error)
    }

    async fn relay(
        self: &Arc<Self>,
        params: Value,
        peer_pid: Option<u32>,
    ) -> Result<crate::access::server::RelayHandshake, api_v1::ErrorBody> {
        self.accept_relay(params, peer_pid)
            .await
            .map_err(api::project_error)
    }

    fn closing(&self) -> watch::Receiver<Option<String>> {
        self.lifecycle.closing()
    }

    fn draining(&self) -> Option<api_v1::ErrorBody> {
        self.lifecycle.draining()
    }

    fn work(&self) -> Option<WorkGuard> {
        self.lifecycle.begin(Work::Connection)
    }

    fn relay_run_ended(&self, work: &mut WorkGuard) {
        work.relay_run_ended();
    }
}

impl Daemon {
    pub(crate) async fn run_api_call(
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

    pub(crate) fn call_with_result<'a>(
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
                let Some(_active) = self.lifecycle.begin(Work::Send) else {
                    return Err(api::error(
                        "unavailable",
                        "Facade Framework is shutting down",
                    ));
                };
                self.route_send(caller, args, incoming, cancel, send)
                    .await
                    .map(|result| CallResult::Sent(Box::new(result)))
                    .map_err(api::project_error)
            });
        }
        Box::pin(async move {
            let Some(_active) = self.lifecycle.begin(Work::Call) else {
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
                    .lifecycle
                    .take_over(args, self.clone())
                    .await
                    .map(CallResult::serialized);
            }
            if let wire::DaemonCall::MachineRemove(args) = call {
                require_person(caller).map_err(api::project_error)?;
                // SEC-36, SEC-37: with a scope the result says what became of each side.
                if let Some(scope) = args.scope {
                    return self
                        .remove_machine_with_scope(args, scope)
                        .await
                        .map(CallResult::serialized)
                        .map_err(api::project_error);
                }
                let (removed, authorization) = self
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
                if incoming.is_none() && caller.machine_id() == self.machine_id {
                    error
                        .data
                        .details
                        .get_or_insert_default()
                        .insert("removed".into(), value_of(removed));
                }
                return Err(error);
            }
            let deadline = send.deadline.or_else(|| {
                incoming
                    .as_ref()
                    .and_then(|forward| forward.remaining)
                    .map(|left| Instant::now() + left)
            });
            let route = CallRoute {
                incoming,
                deadline,
                progress,
            };
            self.dispatch_api_call(caller, call, when_full, cancel, route)
                .await
                .map_err(api::project_error)
        })
    }

    async fn dispatch_api_call(
        self: &Arc<Self>,
        caller: &Caller,
        call: wire::DaemonCall,
        when_full: WhenFull,
        cancel: Cancel,
        route: CallRoute,
    ) -> Result<CallResult, ErrorBody> {
        use wire::DaemonCall::*;
        let CallRoute {
            incoming,
            deadline,
            progress,
        } = route;
        let forwarded = incoming.is_some();
        match call {
            AgentList(args) => {
                let scope = args.scope.unwrap_or(wire::Scope::Reachable);
                // A caller with a deadline, such as list_agents, gets what answered by then.
                let until = deadline.map(tokio::time::Instant::from_std);
                let result = self.list_scoped_agents(caller, scope, until).await?;
                Ok(CallResult::Listed(result))
            }
            AgentStop(args) => {
                let result = self
                    .stop_selection(
                        caller,
                        args.selection,
                        cancel,
                        deadline,
                        forwarded,
                        progress.and_then(CallProgress::stop),
                    )
                    .await?;
                Ok(CallResult::Stopped(result))
            }
            AgentResumeList(args) => self
                .api_resume_candidates(caller, args, forwarded)
                .await
                .map(CallResult::serialized),
            AgentResume(args) => self
                .api_resume(
                    caller,
                    args,
                    forwarded,
                    StartupWait {
                        cancel,
                        queued: progress.and_then(CallProgress::startup),
                    },
                )
                .await
                .map(CallResult::serialized),
            AgentStart(args) => {
                if forwarded && matches!(args.scope, Some(wire::SingleMachineScope::Machine { .. }))
                {
                    return Err(ErrorBody::invalid_argument(
                        "A forwarded start needs local scope",
                    ));
                }
                self.start_request(
                    caller,
                    args,
                    incoming,
                    StartupWait {
                        cancel,
                        queued: progress.and_then(CallProgress::startup),
                    },
                    deadline,
                )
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
                    cancel,
                    incoming,
                )
                .await
            }
            AgentRemove(args) => {
                self.agent_operation(
                    caller,
                    AgentAction::Remove,
                    args.target,
                    when_full,
                    cancel,
                    incoming,
                )
                .await
            }
            AgentRename(args) => {
                self.agent_operation(
                    caller,
                    AgentAction::Rename(args.name),
                    args.target,
                    when_full,
                    cancel,
                    incoming,
                )
                .await
            }
            AgentScreen(args) => {
                self.agent_operation(
                    caller,
                    AgentAction::Screen(args.lines),
                    args.target,
                    when_full,
                    cancel,
                    incoming,
                )
                .await
            }
            AgentType(args) => {
                self.agent_operation(
                    caller,
                    AgentAction::Type(args.input, deadline),
                    args.target,
                    when_full,
                    cancel,
                    incoming,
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
                    && caller.machine_id() == self.machine_id;
                let machines: Vec<_> = self
                    .machine_roster(disclose)?
                    .into_iter()
                    .map(|machine| api::project_machine(machine, disclose))
                    .collect();
                Ok(CallResult::Machines(wire::MachineListResult { machines }))
            }
            MachineRename(args) => {
                require_person(caller)?;
                if !forwarded {
                    let target = self.select_machine(machine_selector(&args.machine)?)?;
                    if target.machine_id != self.machine_id {
                        self.ensure_machine_route(&target.machine_id, caller)
                            .await?;
                        return self
                            .network_call::<wire::MachineRename>(
                                &target.machine_id,
                                caller,
                                args,
                                None,
                            )
                            .await
                            .map(CallResult::Wire);
                    }
                }
                Ok(CallResult::serialized(
                    self.rename_local_machine(args.name).await?,
                ))
            }
            DaemonLog(args) => {
                require_person(caller)?;
                let lines = args
                    .lines
                    .unwrap_or(crate::records::lifecycle::MAX_LOG_LINES);
                Ok(CallResult::serialized(wire::LogResult {
                    lines: blocking_in_place(|| crate::records::lifecycle::last_lines(lines))?,
                }))
            }
            InternalAgentRecords(args) if forwarded => Ok(CallResult::serialized(
                self.local_agent_records(caller, args.active)?,
            )),
            InternalResumeRecords(_) if forwarded => {
                require_person(caller)?;
                let records = self
                    .local_resume_candidates(
                        &crate::control::resume::ResumeFilter {
                            all: true,
                            ..Default::default()
                        },
                        false,
                        matches!(caller, Caller::Terminal { .. }),
                    )
                    .await?;
                Ok(CallResult::serialized(
                    records
                        .into_iter()
                        .map(crate::control::resume::ResumeCandidate::into_wire)
                        .collect::<Vec<_>>(),
                ))
            }
            InternalAttachResize(args) if forwarded => {
                self.resize_forwarded_viewer(caller, args).await?;
                Ok(CallResult::serialized(api_v1::EmptyResult {}))
            }
            InternalDeliverStartResult(args) if forwarded => {
                self.accept_start_result(caller, args, incoming.and_then(|call| call.remaining))
                    .await?;
                Ok(CallResult::serialized(api_v1::EmptyResult {}))
            }
            InternalDeliverWaitNotice(args) if forwarded => {
                self.deliver_wait_notice(
                    caller,
                    decode_value(value_of(args))?,
                    incoming.and_then(|call| call.remaining),
                )
                .await?;
                Ok(CallResult::serialized(api_v1::EmptyResult {}))
            }
            InternalDeliverNotice(args) if forwarded => {
                self.deliver_notice(caller, args, incoming.and_then(|call| call.remaining))
                    .await?;
                Ok(CallResult::serialized(api_v1::EmptyResult {}))
            }
            InternalCommandReply(args) if forwarded => {
                self.accept_command_reply(caller, args)?;
                Ok(CallResult::serialized(api_v1::EmptyResult {}))
            }
            _ => Err(ErrorBody::refused(
                "The operation is unavailable on this connection",
            )),
        }
    }

    async fn start_request(
        self: &Arc<Self>,
        caller: &Caller,
        mut args: wire::StartArgs,
        incoming: Option<Forwarded>,
        mut wait: StartupWait,
        deadline: Option<Instant>,
    ) -> Result<wire::StartResult, ErrorBody> {
        let by_model = matches!(caller, Caller::Agent { .. });
        let unattended = shell_unattended(caller, args.env.as_mut());
        if by_model && !args.args.is_empty() {
            return Err(ErrorBody::invalid_argument(
                "start_agent requires a configured CLI name without command-line arguments",
            ));
        }
        // A managed MCP start carries the verified caller's terminal colors.
        let colors = args
            .env
            .as_mut()
            .and_then(facade_base::launch::take_terminal_colors)
            .filter(|_| matches!(caller, Caller::Terminal { .. } | Caller::Agent { .. }));
        let machine = api::single_machine(args.scope.take());
        let name = incoming
            .as_ref()
            .and_then(|call| call.from_name.clone())
            .or_else(|| match caller {
                Caller::Agent { agent, .. } if agent.machine_id == self.machine_id => self
                    .get_agent(&agent.agent_id)
                    .map(|agent| agent.info().name),
                _ => None,
            });
        if incoming.is_none()
            && let Some(machine) = self.machine_for(machine.as_deref())?
            && machine != self.machine_id
        {
            args.env = Some(launch_environment(colors.as_ref(), unattended).unwrap_or_default());
            if args.folder_is_default {
                args.folder = None;
            }
            if effect_time_left(deadline).is_ok() {
                self.ensure_route_to_run(&machine, caller).await?;
            }
            let has_key = args.request_id.is_some();
            let start_result =
                if by_model && args.prompt.is_some() && effect_time_left(deadline).is_ok() {
                    Some(wire::MessageRef {
                        message_id: self.messages.reserve_result()?.message_id,
                        machine_id: self.machine_id.clone(),
                    })
                } else {
                    None
                };
            let call = api::call::<wire::AgentStart>(args);
            let owed = start_result.clone();
            let result = match effect_time_left(deadline) {
                Ok(_) => {
                    let request = wire::ForwardParams {
                        route: Vec::new(),
                        caller: caller.clone(),
                        request: wire::ForwardRequest::Call(call),
                        time_left_ms: None,
                        from_name: name,
                        start_result,
                    };
                    let forwarding = self.call_peer_reporting(
                        &machine,
                        request,
                        deadline.map(tokio::time::Instant::from_std),
                        wait.queued.take().map(CallProgress::StartupQueued),
                    );
                    tokio::select! {
                        biased;
                        () = wait.cancel.requested() => {
                            return Err(ErrorBody::new(Reason::Cancelled, "The start call was cancelled"));
                        }
                        result = forwarding => result?,
                    }
                }
                Err(_) if has_key => self.forward_start_receipt(&machine, caller, call).await?,
                Err(error) => return Err(error),
            };
            let mut result: wire::StartResult = decode_value(result)?;
            // Over a one-way connection, the start result can arrive only while it stays open.
            if let Some(owed) = owed
                && let Some(hold) = self.network.hold_route(&machine)
            {
                self.result_waits.keep(
                    crate::bus::result_waits::start_key(&owed.machine_id, &owed.message_id),
                    hold,
                    crate::bus::result_waits::START_RESULT_WAIT,
                );
            }
            result.agent.address =
                self.agent_address(&api::agent_ref(result.agent.reference.clone()))?;
            return Ok(result);
        }
        let start_result = incoming.as_ref().and_then(|call| call.start_result.clone());
        if let Some(result) = &start_result
            && (!by_model || args.prompt.is_none() || result.machine_id != caller.machine_id())
        {
            return Err(ErrorBody::invalid_argument(
                "The start result has no reservation on the creator's machine",
            ));
        }
        // The creator waits for this start's result over the connection the start came on. A
        // failed start owes none, and drops the hold as it returns.
        let owed = start_result.as_ref().and_then(|result| {
            let key = crate::bus::result_waits::start_key(&result.machine_id, &result.message_id);
            self.network
                .hold_route(&result.machine_id)
                .map(|hold| (key, hold))
        });
        if incoming.is_some() {
            args.env = None;
            if args.folder_is_default {
                args.folder = None;
            }
        }
        let mut args = api::start_args(args, start_result, colors.unwrap_or_default());
        let origin = StartOrigin {
            caller: caller.clone(),
            sender: sender_from(caller, name),
            deadline,
            unattended: by_model || unattended,
            launch: if by_model {
                LaunchOrigin::Agent
            } else {
                LaunchOrigin::Person
            },
            wait,
        };
        if effect_time_left(deadline).is_err() {
            // A keyed retry after its deadline can read a receipt without preparing a launch.
            let started = self.start(args, origin).await?;
            self.result_waits.keep_start(owed);
            return self.public_start(started);
        }
        let caller_folder = if let Caller::Agent { agent, .. } = caller
            && agent.machine_id == self.machine_id
        {
            let handle = self
                .get_agent(&agent.agent_id)
                .ok_or_else(|| not_listed(&agent.agent_id))?;
            args.env = self.environment_of(&agent.agent_id).await?;
            (!handle.is_guest()).then(|| handle.info().cwd)
        } else {
            None
        };
        let folder = match (args.folder.take(), caller_folder) {
            (Some(folder), caller_folder) => Some(start_folder(Some(folder), caller_folder, None)?),
            (None, caller_folder) => caller_folder,
        };
        args.from_login_shell = args.env.is_empty();
        let (env, folder) = self.launch_context(folder, args.env).await?;
        args.folder = Some(folder);
        args.env = env;

        // Once a start has a run, let it install even if its call is cancelled.
        if origin.wait.cancel.is_requested() {
            return Err(ErrorBody::new(
                Reason::Cancelled,
                "The start was cancelled before execution",
            ));
        }
        let started = self.start(args, origin).await?;
        self.result_waits.keep_start(owed);
        self.public_start(started)
    }

    async fn agent_operation(
        self: &Arc<Self>,
        caller: &Caller,
        action: AgentAction,
        target: wire::AgentTarget,
        when_full: WhenFull,
        cancel: Cancel,
        incoming: Option<Forwarded>,
    ) -> Result<CallResult, ErrorBody> {
        let (operation, capability) = action.operation();
        let sequence = matches!(
            action,
            AgentAction::Type(wire::TerminalInput::Sequence { .. }, _)
        );
        let reference = if incoming.is_some() {
            match target {
                wire::AgentTarget::Reference(reference)
                    if reference.machine_id == self.machine_id =>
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
            self.addressed_agent(caller, target, capability).await?
        };
        if reference.machine_id != self.machine_id {
            self.ensure_machine_route(&reference.machine_id, caller)
                .await?;
            let deadline = match &action {
                AgentAction::Type(_, deadline) => *deadline,
                _ => None,
            };
            effect_time_left(deadline)?;
            let name = sender_from(caller, self.caller_name(caller)).from_name;
            let result = self
                .forward_call(
                    &reference.machine_id,
                    caller,
                    action.call(&reference),
                    name,
                    None,
                    deadline.map(tokio::time::Instant::from_std),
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
        let agent = self.local_target(caller, &reference, capability)?;
        let address = self.agent_address(&reference)?;
        let result: Result<CallResult, ErrorBody> = async {
            let result = match action {
                AgentAction::Inspect => self.inspect(&agent, caller).await?,
                AgentAction::Remove => {
                    self.remove(&agent, caller).await?;
                    CallResult::serialized(wire::RemoveResult {
                        reference: api::wire_ref(&reference),
                        address,
                    })
                }
                AgentAction::Screen(lines) => {
                    CallResult::Screen(self.read_screen_of(&agent, lines, address).await?)
                }
                AgentAction::Type(input, deadline) => {
                    let label = if matches!(input, wire::TerminalInput::Raw { .. }) {
                        None
                    } else {
                        Some(self.agent_label(&agent)?)
                    };
                    let from_name = incoming
                        .and_then(|call| call.from_name)
                        .or_else(|| self.caller_name(caller));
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
                    let (renamed, previous_name) = self.rename(&agent, &name).await?;
                    CallResult::serialized(wire::RenameResult {
                        agent: self.public_agent(renamed)?,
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
            self.with_agent_error(&agent, error)
        })
    }

    pub(crate) fn local_target(
        &self,
        caller: &Caller,
        reference: &AgentRef,
        operation: OperationTarget,
    ) -> Result<AgentHandle, ErrorBody> {
        let Some(agent) = self.get_agent(&reference.agent_id) else {
            let address = self.agent_address(reference)?;
            let mut error =
                ErrorBody::new(Reason::NotFound, format!("No agent matches {address:?}"));
            if !matches!(caller, Caller::Agent { .. }) {
                error.data.record_removal =
                    blocking_in_place(|| self.store.removal_cause(&reference.agent_id))
                        .map_err(ErrorBody::internal)?
                        .map(|cause| match cause {
                            crate::records::store::RemovalCause::Expired => {
                                facade_base::model::error::AgentRemoval::Expired
                            }
                            crate::records::store::RemovalCause::Removed => {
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
            facade_base::address::AgentKey::Number(&reference.agent_id),
            &reach,
            operation,
            &[self.lookup_candidate(&agent)?],
        )?;
        Ok(agent)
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
            screen.address = self.agent_address(reference)?;
            return Ok(value_of(screen));
        }
        if operation == wire::AgentRemove::NAME {
            response["address"] = value_of(self.agent_address(reference)?);
        }
        if matches!(
            operation,
            wire::AgentInspect::NAME | wire::AgentRename::NAME
        ) {
            response["agent"]["address"] = value_of(self.agent_address(reference)?);
        }
        if operation == wire::AgentInspect::NAME && response["started_by"]["kind"] == "agent" {
            let info: wire::AgentInfo = decode_value(response["agent"].clone())?;
            if let Some(creator) = info.creator {
                response["started_by"]["address"] =
                    value_of(self.agent_address(&api::agent_ref(creator))?);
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
                response["stopped_by"]["address"] = value_of(self.agent_address(&stopper)?);
            }
        }
        if operation == wire::AgentType::NAME
            && let Some(agent) = response.get_mut("agent").filter(|agent| !agent.is_null())
        {
            let mut label: AgentLabel = decode_value(agent.take())?;
            self.project_agent_label(reference, &mut label)?;
            *agent = value_of(api::wire_label(label));
        }
        Ok(response)
    }

    pub(crate) fn project_agent_label(
        &self,
        reference: &AgentRef,
        label: &mut AgentLabel,
    ) -> Result<(), ErrorBody> {
        if label.reference != *reference {
            return Err(ErrorBody::refused("The machine reported a different agent"));
        }
        label.address = self.agent_address(reference)?;
        Ok(())
    }

    pub(crate) fn project_remote_error(&self, mut error: ErrorBody) -> ErrorBody {
        let data = &mut *error.data;
        let mut projected = std::collections::BTreeMap::new();
        for label in &mut data.agents {
            if let Ok(address) = self.agent_address(&label.reference) {
                let original = std::mem::replace(&mut label.address, address);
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
                crate::network::machines::project_machine_query(row, &visible);
            }
        }
        error
    }

    pub(crate) fn agent_label(&self, agent: &AgentHandle) -> Result<AgentLabel, ErrorBody> {
        let info = agent.info();
        let address = self.agent_address(&info.reference())?;
        Ok(agent_label_of(info, address, agent.rule().is_some()))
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

    pub(crate) fn caller_name(&self, caller: &Caller) -> Option<String> {
        let Caller::Agent { agent, .. } = caller else {
            return None;
        };
        (agent.machine_id == self.machine_id)
            .then(|| self.get_agent(&agent.agent_id))
            .flatten()
            .map(|handle| handle.info().name)
    }

    pub(crate) fn lookup_candidate(
        &self,
        agent: &AgentHandle,
    ) -> Result<LookupCandidate, ErrorBody> {
        let (info, stop_pending) = agent.stop_projection();
        Ok(LookupCandidate {
            info: self.public_agent(info)?,
            has_rule: agent.rule().is_some(),
            renews: crate::records::catalog::renews_unsaved_session(agent.rule()),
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
                        let renews = crate::records::catalog::renews_unsaved_session(agent.rule());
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
            .filter(|info| info.machine_id == self.machine_id)
            .map(|info| info.agent_id.as_str())
            .collect();
        let launches = blocking_in_place(|| self.store.launch_details_for(&ids))
            .map_err(ErrorBody::internal)?;
        Ok(AgentProjection {
            daemon: self,
            launches,
            addresses,
        })
    }

    pub(crate) fn public_agent(&self, info: ManagedAgent) -> Result<wire::AgentInfo, ErrorBody> {
        let fields = if info.machine_id == self.machine_id {
            blocking_in_place(|| self.store.launch_details(&info.agent_id))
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
        let title = (info.machine_id == self.machine_id)
            .then(|| self.get_agent(&info.agent_id))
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
            reference: api::wire_ref(&info.reference()),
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
            process: info.process.into(),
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

    pub(crate) fn public_message(&self, message: Message) -> Result<wire::Message, ErrorBody> {
        let from_name = sender_role_label(&message.from)
            .map(str::to_owned)
            .or(message.from_name);
        let text = match &message.result {
            Some(result) => {
                crate::bus::notices::render_start_result(result, &self.machine_identities()?)?
            }
            None => message.text,
        };
        let result = message
            .result
            .map(|result| {
                self.public_agent(result.agent)
                    .map(|agent| wire::StartOutcome {
                        agent,
                        prompt: result.prompt,
                    })
            })
            .transpose()?;
        Ok(wire::Message {
            message_id: message.message_id,
            message_ref: message.message_ref.map(api::wire_message_ref),
            from: if message.from == "human" {
                "command_line".into()
            } else {
                message.from
            },
            from_name,
            from_machine_id: message.from_machine_id,
            to: message.to,
            text,
            reply_to: message.reply_to,
            reply_to_machine_id: message.reply_to_machine_id,
            call_id: message.call_id,
            result,
            at: message.at,
            delivery: message.delivery,
        })
    }

    fn public_start(
        &self,
        started: crate::control::start::Started,
    ) -> Result<wire::StartResult, ErrorBody> {
        Ok(wire::StartResult {
            agent: self.public_agent(started.agent)?,
            prompt: started
                .prompt
                .map(|prompt| self.public_message(prompt))
                .transpose()?,
            result_message_id: started.result_message_id,
            result_message_machine_id: started.result_message_machine_id,
            repeated: started.repeated,
            outside_desktop: self.outside_desktop,
        })
    }

    fn started_by(&self, agent: &wire::AgentInfo) -> Result<Option<AgentCreator>, ErrorBody> {
        Ok(match agent.creator_kind {
            Some(CreatorKind::Agent) => agent
                .creator
                .as_ref()
                .map(|creator| {
                    self.agent_address(&api::agent_ref(creator.clone()))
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
                address: self.agent_address(&AgentRef {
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
                agent: self.public_agent(agent.info())?,
                started_by: None,
                stopped_by: None,
                rule: None,
                input: InputInfo {
                    state: InputState::Unknown,
                    evidence: "The guest runs in its own terminal.".into(),
                    mechanism: None,
                    hidden: None,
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
        let mut info = self.public_agent(record)?;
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

    async fn read_screen_of(
        &self,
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
            process: info.process.into(),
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
        effect_time_left(deadline)?;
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

    async fn cli_list_request(
        &self,
        caller: &Caller,
        mut args: wire::CliListArgs,
        forwarded: bool,
    ) -> Result<Value, ErrorBody> {
        if !forwarded
            && let Some(id) = self.machine_for(api::single_machine(args.scope.take()).as_deref())?
            && id != self.machine_id
        {
            self.ensure_machine_route(&id, caller).await?;
            args.env = None;
            // Once the route is open, a person's listing waits LIST_DEADLINE, as a query waits
            // for each machine's records. A peer that went silent leaves its session open until
            // the transport gives up, which can take minutes on the end that did not dial.
            let wait = Query::Clis.wakes(caller).then_some(LIST_DEADLINE);
            return self
                .network_call::<wire::CliList>(&id, caller, args, wait)
                .await;
        }
        Ok(value_of(
            self.cli_list(args.folder, args.env.unwrap_or_default())
                .await?,
        ))
    }

    async fn location_request(
        &self,
        caller: &Caller,
        mut args: wire::LocationListArgs,
        forwarded: bool,
    ) -> Result<Value, ErrorBody> {
        if !forwarded
            && let Some(id) = self.machine_for(api::single_machine(args.scope.take()).as_deref())?
            && id != self.machine_id
        {
            self.ensure_machine_route(&id, caller).await?;
            return self
                .network_call::<wire::LocationList>(&id, caller, args, None)
                .await;
        }
        let recent = args.folders.is_empty();
        if recent {
            let (_, home) = self.login_environment().await?;
            let mut stored = self.agent_infos();
            stored.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            args.folders.push(home);
            for record in stored {
                if !args.folders.contains(&record.cwd) && Path::new(&record.cwd).is_dir() {
                    args.folders.push(record.cwd);
                }
            }
        }
        let mut locations = Vec::new();
        for folder in args.folders {
            let path = Path::new(&folder);
            crate::control::locations::preflight(path, None).await?;
            let catalog = crate::control::locations::read_locations(
                std::slice::from_ref(&folder),
                &Default::default(),
            )
            .await;
            locations.extend(
                catalog
                    .locations()
                    .iter()
                    .map(|location| wire::LocationInfo {
                        location_id: location.location_id.clone(),
                        label: location.label.clone(),
                        path: location.path.clone(),
                        kind: location.kind,
                        source_folder: (!recent).then(|| folder.clone()),
                    }),
            );
        }
        Ok(value_of(wire::LocationListResult { locations }))
    }

    async fn status_request(
        &self,
        caller: &Caller,
        mut args: wire::StatusArgs,
        forwarded: bool,
    ) -> Result<Value, ErrorBody> {
        require_person(caller)?;
        if !forwarded
            && let Some(id) = self.machine_for(api::single_machine(args.scope.take()).as_deref())?
            && id != self.machine_id
        {
            self.ensure_machine_route(&id, caller).await?;
            return self
                .network_call::<wire::DaemonStatus>(&id, caller, wire::StatusArgs::default(), None)
                .await;
        }
        Ok(value_of(wire::StatusResult {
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
            keeper_pid: self.runtime.keeper().map(|keeper| keeper.pid),
            agent_count: self.active_count() as u64,
            machines: if !forwarded && matches!(caller, Caller::Terminal { .. }) {
                // Lists what each machine can start, and names the ones that could not be reached.
                self.probe_machine_queries(None, caller, Query::Status.wakes(caller), None)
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
                self.public_machines()?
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

    pub(crate) fn active_count(&self) -> usize {
        self.agents()
            .iter()
            .filter(|agent| {
                let info = agent.info();
                !info.guest && info.process == ProcessState::Running
            })
            .count()
    }
}

pub(crate) fn stored_message(message: wire::Message) -> Message {
    let result = message.result.map(|result| {
        let agent = result.agent;
        let state = match agent.state {
            AgentState::Starting => ManagedAgentState::Starting,
            AgentState::Working => ManagedAgentState::Working,
            AgentState::WaitingForYou => ManagedAgentState::WaitingForYou,
            AgentState::JustDone => ManagedAgentState::JustDone,
            AgentState::Idle => ManagedAgentState::Idle,
            AgentState::Error => ManagedAgentState::Error,
            AgentState::Ended => ManagedAgentState::Ended,
            _ => ManagedAgentState::Unknown,
        };
        StartOutcome {
            prompt: result.prompt,
            agent: ManagedAgent {
                agent_id: agent.reference.agent_id,
                address: Some(agent.address),
                label: agent.label,
                unreachable: agent.unreachable,
                name: agent.name,
                cli: agent.cli,
                location_id: location_id(&agent.cwd),
                cwd: agent.cwd,
                machine_id: agent.reference.machine_id.clone(),
                windows: Vec::new(),
                location_source_window: None,
                pid: agent.pid,
                process: match agent.process {
                    wire::ProcessState::Running => ProcessState::Running,
                    wire::ProcessState::Ended => ProcessState::Ended,
                    wire::ProcessState::Unknown => ProcessState::Unknown,
                },
                cols: agent.size.map(|size| size.cols),
                rows: agent.size.map(|size| size.rows),
                created_at: agent.created_at,
                creator_machine_id: agent
                    .creator
                    .as_ref()
                    .filter(|creator| creator.machine_id != agent.reference.machine_id)
                    .map(|creator| creator.machine_id.clone()),
                creator: agent.creator.map(|creator| creator.agent_id),
                root_machine_id: (agent.root.machine_id != agent.reference.machine_id)
                    .then_some(agent.root.machine_id),
                root: agent.root.agent_id,
                yolo: agent.yolo,
                exit: agent.exit,
                session: agent.session,
                state,
                state_detail: agent.state_detail,
                said: agent.said,
                tools_state: agent.tools_state,
                tools_reason: agent.tools_reason,
                guest: agent.kind == AgentKind::Guest,
            },
        }
    });
    Message {
        message_id: message.message_id,
        message_ref: message.message_ref.map(api::message_ref),
        from: message.from,
        from_name: message.from_name,
        from_machine_id: message.from_machine_id,
        to: message.to,
        text: message.text,
        reply_to: message.reply_to,
        reply_to_machine_id: message.reply_to_machine_id,
        command_line_reply: false,
        from_window: None,
        call_id: message.call_id,
        result,
        at: message.at,
        delivery: message.delivery,
    }
}

/// Takes the launch context out of any caller's environment and returns a Terminal caller's colors.
pub(crate) fn shell_launch_colors(
    caller: &Caller,
    env: Option<&mut std::collections::BTreeMap<String, String>>,
) -> Option<TerminalColors> {
    env.and_then(facade_base::launch::take_terminal_colors)
        .filter(|_| matches!(caller, Caller::Terminal { .. }))
}

/// Takes the private Shell launch choice from the environment before a CLI can inherit it.
pub(crate) fn shell_unattended(
    caller: &Caller,
    env: Option<&mut std::collections::BTreeMap<String, String>>,
) -> bool {
    env.is_some_and(facade_base::launch::take_unattended)
        && matches!(caller, Caller::Terminal { .. })
}

/// The only environment a start or resume forwards to another machine.
pub(crate) fn launch_environment(
    colors: Option<&TerminalColors>,
    unattended: bool,
) -> Option<std::collections::BTreeMap<String, String>> {
    let mut env = std::collections::BTreeMap::new();
    if let Some(colors) = colors {
        facade_base::launch::carry_terminal_colors(&mut env, colors);
    }
    facade_base::launch::carry_unattended(&mut env, unattended);
    (!env.is_empty()).then_some(env)
}

pub(crate) fn terminal_colors(
    caller: &Caller,
    colors: Option<wire::TerminalColors>,
) -> Result<Option<TerminalColors>, ErrorBody> {
    match colors {
        Some(colors) if matches!(caller, Caller::Ide { .. }) => {
            crate::control::guests::presence::terminal_colors(&colors).map(Some)
        }
        Some(_) => Err(ErrorBody::refused("Only an editor sets terminal colors")),
        None => Ok(None),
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

pub(crate) fn check_size(cols: u16, rows: u16) -> Result<(), ErrorBody> {
    if cols < 2 || rows < 1 {
        let message = "Terminal size must be at least 2 columns and 1 row";
        return Err(ErrorBody::invalid_argument(message));
    }
    Ok(())
}

fn start_folder(
    supplied: Option<String>,
    caller_folder: Option<String>,
    login_folder: Option<String>,
) -> Result<String, ErrorBody> {
    let folder = match (supplied, caller_folder) {
        (Some(folder), Some(caller)) if !folder.is_empty() && Path::new(&folder).is_relative() => {
            Path::new(&caller)
                .join(folder)
                .to_string_lossy()
                .into_owned()
        }
        (Some(folder), _) => folder,
        (None, caller) => caller.or(login_folder).unwrap_or_default(),
    };
    if !Path::new(&folder).is_absolute() {
        return Err(ErrorBody::invalid_argument(format!(
            "folder must be an absolute path; received {folder}"
        )));
    }
    Ok(folder)
}

#[cfg(test)]
#[test]
fn start_folders_default_only_when_omitted() {
    let (caller, login) = if cfg!(windows) {
        (r"C:\caller", r"D:\login")
    } else {
        ("/caller", "/login")
    };
    let from_caller = |folder| start_folder(folder, Some(caller.into()), None);
    let on_remote = |folder| start_folder(folder, None, Some(login.into()));
    assert_eq!(from_caller(None).unwrap(), caller);
    assert_eq!(
        Path::new(&from_caller(Some("inside".into())).unwrap()),
        Path::new(caller).join("inside")
    );
    assert_eq!(on_remote(None).unwrap(), login);
    assert_eq!(on_remote(Some(caller.into())).unwrap(), caller);
    assert!(on_remote(Some("inside".into())).is_err());
    assert!(on_remote(Some(String::new())).is_err());
    assert!(from_caller(Some(String::new())).is_err());
    assert!(start_folder(None, None, None).is_err());
}

pub(crate) fn not_listed(id: &str) -> ErrorBody {
    facade_base::test_points::mark_for_test("refused-mcp-hello");
    let message = format!("The agent this client acts for, {id}, is not listed");
    ErrorBody::new(Reason::NotFound, message)
}

pub(crate) fn value_of(value: impl Serialize) -> Value {
    serde_json::to_value(value).expect("protocol value must serialize")
}

#[cfg(test)]
mod tests {
    use facade_base::test_support::TestFolder;
    use tokio::time::timeout;

    use super::*;
    use crate::records::agents::tests::{FIVE_SECONDS, daemon, pixel};

    /// `older_lines` means more lines are available above the ones returned. Only `trimmed`
    /// indicates that the screen has discarded rows.
    #[tokio::test]
    async fn term_11_lines_above_the_ones_read_are_not_lines_lost() {
        let folder = TestFolder::new("lines-above-none-lost");
        let daemon = daemon(&folder).await;
        let (agent, mut cli) = pixel(&daemon, None, false).await;
        // Write enough lines to scroll past the terminal's 24 rows without filling the scrollback
        // buffer.
        let lines: Vec<_> = (1..=40).map(|line| format!("line {line}")).collect();
        let output = format!("\x1b[2J\x1b[H{}", lines.join("\r\n"));
        cli.write_output(output.as_bytes()).unwrap();
        let read = timeout(FIVE_SECONDS, async {
            loop {
                let read = daemon.read_screen_of(&agent, Some(4), String::new());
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
