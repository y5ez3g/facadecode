//! Starts agents and supplies each run's environment and instructions. The daemon assigns an agent
//! number, starts the process, saves the record, starts the actor and lists the agent, in that
//! order (docs/framework/islands/architecture.md).

use std::collections::{BTreeMap, hash_map::Entry};
use std::path::Path;
use std::sync::Arc;

use facade_base::api_v1::daemon::Caller;
use facade_base::api_v1::{Size, daemon as wire};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::process::ProcessState;
use facade_base::ssh::RemoteStart;
use facade_base::test_points::{gate_for_test, pause_for_test};
use facade_base::texts::instructions::{self, Creator, ManagedRun};
use facade_base::{model::agent::AgentRef, model::message::MessageRef};
use facade_base::{
    model::agent::{ManagedAgent, ManagedAgentState, ToolsState},
    model::machine::location_id,
    model::message::{Message, Sender},
};
use facade_kernel::runtime::{LaunchRequest, RunRequest, StartSlot};
use tokio::sync::watch;

use crate::bus::pending_message;
use crate::control::launch::{self, Configured, StartRequest};
use crate::control::startup_slots::{StartupSlot, StartupWait};
use crate::control::{Control, locations};
use crate::network::{CallContext, CallProgress, sender_from, session_open_in};
use crate::records::api::decode_value;
use crate::records::{
    AgentRecord, CreationSource, InitialLaunch, RelayRunRecord, StartKey, Work, api, log,
    time_limits,
};

/// The launch note of a child kept at YOLO off by the agent that started it (SEC-9).
const YOLO_OFF_FOR_CREATOR: &str = "YOLO is off for this run because the agent that started it \
    has YOLO off, overriding this machine's setting.";

/// The CLI rule and session ID on this machine.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct SessionKey {
    rule: String,
    session: String,
}

pub(super) struct SessionClaim<'a> {
    control: &'a Control,
    key: SessionKey,
}

impl Drop for SessionClaim<'_> {
    fn drop(&mut self) {
        self.control
            .claimed_sessions
            .lock()
            .unwrap()
            .remove(&self.key);
    }
}

/// Who requested a launch, including one that reopens a native session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LaunchOrigin {
    /// A person using Shell or VS Code.
    Person,
    /// An agent using an MCP tool.
    Agent,
}

pub(super) struct StartOrigin {
    pub(super) caller: Caller,
    pub(super) sender: Sender,
    pub(super) launch: LaunchOrigin,
    pub(super) unattended: bool,
    pub(super) deadline: Option<std::time::Instant>,
    pub(super) wait: StartupWait,
}

struct AdmittedStart {
    origin: StartOrigin,
    slot: StartupSlot,
}

/// Where an agent starts: its folder, the ID of the location that holds the folder, and what runs
/// there.
struct Destination {
    cwd: String,
    location_id: String,
    command: Vec<String>,
}

impl StartOrigin {
    fn source(&self) -> CreationSource {
        match self.caller {
            Caller::Agent { .. } => CreationSource::Agent,
            Caller::Terminal { .. } => CreationSource::CommandLine,
            Caller::Ide { .. } => CreationSource::VsCode,
        }
    }

    fn key(&self, request_id: String) -> StartKey {
        StartKey {
            machine_id: self.caller.machine_id().to_string(),
            agent_id: match &self.caller {
                Caller::Agent { agent, .. } => Some(agent.agent_id.clone()),
                _ => None,
            },
            request_id,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Started {
    pub(crate) agent: ManagedAgent,
    pub(crate) prompt: Option<facade_base::model::message::Message>,
    /// The message that will carry the start's result to its creator.
    pub(super) result_message: Option<MessageRef>,
    pub(crate) repeated: bool,
}

/// The result of a start request, or `None` while it is pending.
pub(super) type StartAnswer = Option<Result<Started, ErrorBody>>;

/// A start under way with a request ID: the calls that repeat it meanwhile get its answer. It
/// lets go of its key once it answers, or ends without one; the record keeps the ID from then on.
struct StartUnderWay {
    control: Arc<Control>,
    key: StartKey,
    answer: watch::Sender<StartAnswer>,
}

impl StartUnderWay {
    fn answer(&self, answer: Result<Started, ErrorBody>) {
        self.control.starting.lock().unwrap().remove(&self.key);
        self.answer.send_replace(Some(answer));
    }
}

impl Drop for StartUnderWay {
    fn drop(&mut self) {
        self.control.starting.lock().unwrap().remove(&self.key);
    }
}

impl Control {
    /// Starts an agent for `caller` on the machine selected by `args`.
    pub(crate) async fn start(
        self: &Arc<Self>,
        caller: &Caller,
        mut args: wire::StartArgs,
        context: CallContext,
    ) -> Result<wire::StartResult, ErrorBody> {
        let CallContext {
            cancel,
            deadline,
            incoming,
            progress,
        } = context;
        let mut wait = StartupWait {
            cancel,
            queued: progress.and_then(CallProgress::startup),
        };
        let by_model = matches!(caller, Caller::Agent { .. });
        let unattended = launch::shell_unattended(caller, args.env.as_mut());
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
                Caller::Agent { agent, .. } if agent.machine_id == self.records.machine_id() => {
                    self.records
                        .agent(&agent.agent_id)
                        .map(|agent| agent.info().name)
                }
                _ => None,
            });
        if incoming.is_none()
            && let Some(machine) = self.network.machine_for(machine.as_deref())?
            && machine != self.records.machine_id()
        {
            args.env =
                Some(launch::launch_environment(colors.as_ref(), unattended).unwrap_or_default());
            if args.folder_is_default {
                args.folder = None;
            }
            if api::effect_time_left(deadline).is_ok() {
                self.network
                    .open_route(&machine, caller, RemoteStart::WakeOrInstall)
                    .await?;
            }
            let has_key = args.request_id.is_some();
            let start_result =
                if by_model && args.prompt.is_some() && api::effect_time_left(deadline).is_ok() {
                    Some(wire::MessageRef {
                        message_id: self.bus.reserve_result()?.message_id,
                        machine_id: self.records.machine_id().to_owned(),
                    })
                } else {
                    None
                };
            let call = api::call::<wire::AgentStart>(args);
            let owed = start_result.clone();
            let result = match api::effect_time_left(deadline) {
                Ok(_) => {
                    let request = wire::ForwardParams {
                        start_result,
                        ..api::forward(caller, call, name)
                    };
                    let forwarding = self.network.forward(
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
                Err(_) if has_key => {
                    self.network
                        .forward_start_receipt(&machine, caller, call)
                        .await?
                }
                Err(error) => return Err(error),
            };
            let mut result: wire::StartResult = decode_value(result)?;
            // Over a one-way connection, the start result can arrive only while it stays open.
            if let Some(owed) = &owed {
                self.bus
                    .keep_for_result(self.bus.hold_for_result(&machine, owed));
            }
            result.agent.address = self
                .network
                .agent_address(&api::agent_ref(result.agent.reference.clone()))?;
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
        let owed = start_result
            .as_ref()
            .and_then(|result| self.bus.hold_for_result(&result.machine_id, result));
        if incoming.is_some() {
            args.env = None;
            if args.folder_is_default {
                args.folder = None;
            }
        }
        let mut args = launch::start_args(args, start_result, colors.unwrap_or_default());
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
        if api::effect_time_left(deadline).is_err() {
            // A keyed retry after its deadline can read a receipt without preparing a launch.
            let started = self.start_local(args, origin).await?;
            self.bus.keep_for_result(owed);
            return self.public_start(started);
        }
        let caller_folder = if let Caller::Agent { agent, .. } = caller
            && agent.machine_id == self.records.machine_id()
        {
            let handle = self
                .records
                .agent(&agent.agent_id)
                .ok_or_else(|| not_listed(&agent.agent_id))?;
            args.env = self.environment_of(&agent.agent_id).await?;
            (!handle.is_guest()).then(|| handle.info().cwd)
        } else {
            None
        };
        let folder = match (args.folder.take(), caller_folder) {
            (Some(folder), caller_folder) => {
                Some(launch::start_folder(Some(folder), caller_folder, None)?)
            }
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
        let started = self.start_local(args, origin).await?;
        self.bus.keep_for_result(owed);
        self.public_start(started)
    }

    fn public_start(&self, started: Started) -> Result<wire::StartResult, ErrorBody> {
        let (result_message_machine_id, result_message_id) = started
            .result_message
            .map(|message| (message.machine_id, message.message_id))
            .unzip();
        Ok(wire::StartResult {
            agent: self.network.public_agent(started.agent)?,
            prompt: started
                .prompt
                .map(|prompt| self.bus.public_message(prompt))
                .transpose()?,
            result_message_id,
            result_message_machine_id,
            repeated: started.repeated,
            outside_desktop: self.outside_desktop,
        })
    }

    /// Starts and installs a managed run, with the same request key on retries.
    async fn start_local(
        self: &Arc<Self>,
        args: StartRequest,
        origin: StartOrigin,
    ) -> Result<Started, ErrorBody> {
        let received = facade_base::perf_now!();
        let started = self.start_requested(args, origin).await;
        if let Ok(started) = &started {
            facade_base::perf_mark_at!(received, "c4.daemon.received", started.agent.agent_id);
            facade_base::perf_mark!("c4.daemon.answer", started.agent.agent_id);
        }
        started
    }

    async fn start_requested(
        self: &Arc<Self>,
        args: StartRequest,
        origin: StartOrigin,
    ) -> Result<Started, ErrorBody> {
        let Some(request_id) = args.request_id.clone() else {
            return self.start_once(args, origin, None).await;
        };
        api::check_request_id(&request_id)?;
        let key = origin.key(request_id.clone());
        let from = origin.sender.from.clone();
        let under_way = {
            let mut starting = self.starting.lock().unwrap();
            // If a handover cut off a start, the Shell repeats it and takes some reasons for a
            // refusal as proof that no agent started (`DaemonClient::call_reporting_start`). Before
            // this check, a start from a terminal must not give any of those reasons.
            if let Some(answer) = starting.get(&key) {
                Err(answer.clone())
            } else if let Some(answer) = self.started_before(&key)? {
                log(
                    "info",
                    &format!(
                        "#{}'s start request {request_id} answers #{} again, as it stands",
                        from, answer.agent.agent_id
                    ),
                );
                return Ok(answer);
            } else {
                api::effect_time_left(origin.deadline)?;
                let (answer, answered) = watch::channel(None);
                starting.insert(key.clone(), answered);
                Ok(StartUnderWay {
                    control: self.clone(),
                    key,
                    answer,
                })
            }
        };
        let mut answered = match under_way {
            Ok(held) => {
                let answer = self.start_once(args, origin, None).await;
                held.answer(answer.clone());
                return answer;
            }
            Err(answered) => answered,
        };
        let answer = match answered.wait_for(Option::is_some).await {
            Ok(answer) => answer.clone().expect("an answered start"),
            Err(_) => Err(ErrorBody::new(
                Reason::Internal,
                facade_base::texts::START_WITHOUT_RESULT,
            )),
        };
        if let Ok(answer) = &answer {
            log(
                "info",
                &format!(
                    "#{}'s start request {request_id} answers #{} again, as it started",
                    from, answer.agent.agent_id
                ),
            );
        }
        answer.map(|answer| Started {
            repeated: true,
            ..answer
        })
    }

    /// The agent `creator` (none for the person) started with `request_id` within the hour, as a
    /// repeat answers it: as it stands now, with its prompt as it stands, and the result an
    /// agent's start is owed.
    fn started_before(&self, key: &StartKey) -> Result<Option<Started>, ErrorBody> {
        let since = time_limits::an_hour_ago();
        let found =
            facade_base::task::blocking_in_place(|| self.records.store().find_start(key, &since))
                .map_err(ErrorBody::internal)?;
        let Some(kept) = found else {
            return Ok(None);
        };
        let Some(agent) = self.records.agent(&kept.agent_id) else {
            return Ok(None);
        };
        Ok(Some(Started {
            agent: agent.info(),
            prompt: kept
                .prompt
                .and_then(|number| self.bus.message(&format!("m{number}"))),
            result_message: kept.result,
            repeated: true,
        }))
    }

    /// One start: its CLI's entry, model, effort and prompt checked first, then its worktree made
    /// where it asks for one, then its CLI started there (DAPI-20, LIFE-34, LIFE-35). A start that fails after making
    /// its worktree says that the worktree stays.
    pub(super) async fn start_once(
        self: &Arc<Self>,
        args: StartRequest,
        mut origin: StartOrigin,
        session: Option<String>,
    ) -> Result<Started, ErrorBody> {
        api::effect_time_left(origin.deadline)?;
        gate_for_test("before-start-run");
        let by_model = origin.launch == LaunchOrigin::Agent;
        let reservation = if by_model {
            Some(
                self.startup_slots
                    .acquire(
                        true,
                        std::mem::take(&mut origin.wait),
                        self.records.lifecycle(),
                    )
                    .await?,
            )
        } else {
            None
        };
        let (settings, configured, destination) = self.check_local_start(&args).await?;
        api::effect_time_left(origin.deadline)?;
        let slot = match reservation {
            Some(slot) => slot,
            None => {
                self.startup_slots
                    .acquire(
                        false,
                        std::mem::take(&mut origin.wait),
                        self.records.lifecycle(),
                    )
                    .await?
            }
        };
        api::effect_time_left(origin.deadline)?;
        let Some(_starting) = self.records.lifecycle().begin(Work::Start) else {
            return Err(ErrorBody::new(
                Reason::Unavailable,
                "Facade Framework is shutting down; start the agent again after it is available",
            ));
        };
        let admitted = AdmittedStart { origin, slot };
        let Some(branch) = args.worktree.as_deref() else {
            return self
                .start_in(args, admitted, &settings, configured, destination, session)
                .await;
        };
        let branch = branch.to_owned();
        let source = Path::new(&destination.cwd);
        let made = locations::create_worktree(source, &branch, &self.worktree_creations).await?;
        let start = async {
            let destination = Destination {
                command: configured.command(&made.path, &settings, &args)?,
                cwd: made.path.clone(),
                location_id: made.location_id,
            };
            self.start_in(args, admitted, &settings, configured, destination, session)
                .await
        };
        start.await.map_err(|mut error| {
            error.message.push_str(&format!(
                "; worktree {} on branch {branch} was created and remains",
                made.path
            ));
            error.data.kept = Some(facade_base::model::machine::Kept {
                branch: Some(branch),
                path: Some(made.path),
            });
            error
        })
    }

    async fn check_local_start(
        &self,
        args: &StartRequest,
    ) -> Result<(facade_base::settings::Settings, Configured, Destination), ErrorBody> {
        let folder = args
            .folder
            .as_deref()
            .ok_or_else(|| ErrorBody::internal("Could not resolve the starting folder"))?;
        launch::check_size(args.cols, args.rows)?;
        let settings = launch::read_settings()?;
        let configured = launch::configure(&settings, args, folder)?;
        if let Some(prompt) = args.prompt.as_deref() {
            facade_base::model::message::check_message_text(prompt).map_err(|why| {
                ErrorBody::invalid_argument(format!(
                    "The prompt cannot be sent as a message: {why}"
                ))
            })?;
            if configured.built_in.is_none() {
                return Err(ErrorBody::new(
                    Reason::Unsupported,
                    format!(
                        "{} is a custom program and cannot receive a prompt",
                        configured.cli
                    ),
                ));
            }
        }
        locations::preflight(Path::new(folder), args.worktree.as_deref()).await?;
        let destination = Destination {
            command: configured.command(folder, &settings, args)?,
            cwd: folder.to_string(),
            location_id: location_id(folder),
        };
        Ok((settings, configured, destination))
    }

    async fn start_in(
        self: &Arc<Self>,
        args: StartRequest,
        admitted: AdmittedStart,
        settings: &facade_base::settings::Settings,
        configured: Configured,
        destination: Destination,
        session: Option<String>,
    ) -> Result<Started, ErrorBody> {
        let AdmittedStart { origin, slot } = admitted;
        let Destination {
            cwd: folder,
            location_id: location,
            command,
        } = destination;
        // START-68: before the agent gets its number, and never past the start's deadline.
        let left = api::effect_time_left(origin.deadline)?;
        let want = configured.request(&folder, &args);
        let program = self.runtime.resolve(want, command, left)?;
        api::effect_time_left(origin.deadline)?;
        // SEC-9: an agent's child has YOLO on only where this machine's setting and the agent's
        // own run both have it on, so a run with YOLO off cannot widen its reach through a child.
        // A person's start takes the setting.
        let creator_yolo = !matches!(origin.caller, Caller::Agent { yolo: false, .. });
        let yolo = settings.yolo && creator_yolo;
        let notes = (settings.yolo && !creator_yolo)
            .then(|| YOLO_OFF_FOR_CREATOR.to_owned())
            .into_iter()
            .collect();
        let built_in = configured.built_in;
        let reservation = self.runtime.reserve_start();
        let id = self.records.next_id().await?;
        let _session = built_in
            .zip(session.as_deref())
            .map(|(cli, session)| {
                self.claim_session(
                    &id,
                    cli.name(),
                    session,
                    origin.launch == LaunchOrigin::Person,
                )
            })
            .transpose()?;
        let (creator, root) = match &origin.caller {
            Caller::Agent { agent, root, .. } => (
                Some(crate::records::api::agent_ref(agent.clone())),
                crate::records::api::agent_ref(root.clone()),
            ),
            _ => (
                None,
                AgentRef {
                    machine_id: self.records.machine_id().to_owned(),
                    agent_id: id.clone(),
                },
            ),
        };
        let sender = &origin.sender;
        let given = args
            .name
            .as_deref()
            .map(|name| name.trim_matches(facade_base::model::space::is_space))
            .filter(|name| !name.is_empty());
        let name = match given {
            Some(name) => name.to_string(),
            None => {
                let remote_names = self.network.running_names();
                (self.records).reserve_name(remote_names, settings.names.as_deref())
            }
        };
        let held_name = given.is_none().then_some(name.as_str());
        let release_name = || {
            if let Some(name) = held_name {
                self.records.release_name(name);
            }
        };
        let instructions = self.run_instructions(
            &id,
            &folder,
            yolo,
            Some(origin.source()),
            creator.as_ref(),
            sender.from_name.as_deref(),
        );
        let started = match instructions {
            Ok(instructions) => {
                let launch = LaunchRequest {
                    run: RunRequest {
                        program,
                        unattended: origin.unattended,
                        yolo,
                        session: session.as_deref(),
                        notes,
                        instructions,
                    },
                    size: Size {
                        cols: args.cols,
                        rows: args.rows,
                    },
                    colors: Some(args.colors),
                    slot: StartSlot::new(slot),
                };
                reservation.start(&id, launch).await
            }
            Err(error) => Err(error),
        };
        let started = match started {
            Ok(started) => started,
            Err(error) => {
                release_name();
                return Err(error);
            }
        };
        pause_for_test("after-run-start");
        let run = started.facts();
        let info = ManagedAgent {
            address: None,
            label: None,
            unreachable: false,
            agent_id: id.clone(),
            name: name.clone(),
            cli: configured.cli.clone(),
            location_id: location,
            cwd: folder,
            machine_id: self.records.machine_id().to_owned(),
            pid: Some(run.process.pid),
            process: ProcessState::Running,
            cols: Some(args.cols),
            rows: Some(args.rows),
            created_at: facade_base::time::iso_now(),
            creator: creator.as_ref().map(|agent| agent.agent_id.clone()),
            creator_machine_id: creator.as_ref().map(|agent| agent.machine_id.clone()),
            root: root.agent_id.clone(),
            root_machine_id: Some(root.machine_id.clone()),
            yolo,
            exit: None,
            session,
            state: ManagedAgentState::Starting,
            state_detail: None,
            said: None,
            tools_state: ToolsState::NotInjected,
            tools_reason: None,
            guest: false,
        };
        let record = AgentRecord {
            agent_id: id.clone(),
            name: name.clone(),
            cli: info.cli.clone(),
            cwd: info.cwd.clone(),
            pid: run.process.pid,
            run_birth: Some(run.process.birth.clone()),
            created_at: info.created_at.clone(),
            exit: None,
            rule: built_in.map(|cli| cli.name().to_owned()),
            session: info.session.clone(),
            creator: info.creator.clone(),
            creator_machine_id: info.creator_machine_id.clone(),
            start_machine_id: origin.caller.machine_id().to_string(),
            root: root.agent_id,
            root_machine_id: root.machine_id,
            yolo,
            request_id: args.request_id.clone(),
            prompt: None,
            location_id: info.location_id.clone(),
        };
        // The prompt is committed with the record, so that a start answered with it never loses
        // it; its delivery time begins once the CLI's tools connected or will not.
        let store = self.records.store().clone();
        let source = origin.source();
        let options = configured.saved_options();
        let launch_command = run.launch_command.clone();
        let relay = RelayRunRecord {
            process: run.process.clone(),
            digest: run.credential_digest,
        };
        let kept = match args.prompt.clone() {
            None => {
                api::blocking(move || {
                    store
                        .insert_launch(
                            &record,
                            Some(&InitialLaunch {
                                source,
                                options: &options,
                                relay: &relay,
                                command: launch_command.as_deref(),
                            }),
                        )
                        .map(|()| None)
                })
                .await
            }
            Some(text) => {
                let message = Message {
                    call_id: args.call_id.clone(),
                    from_machine_id: (origin.caller.machine_id() != self.records.machine_id())
                        .then(|| origin.caller.machine_id().to_string()),
                    ..pending_message(sender.clone(), &id, text, None, None)
                };
                let owes = creator.is_some();
                let reserved = args.result_message.clone();
                api::blocking(move || {
                    store
                        .insert_launch_with_prompt(
                            &record,
                            &message,
                            owes,
                            reserved.as_ref(),
                            Some(&InitialLaunch {
                                source,
                                options: &options,
                                relay: &relay,
                                command: launch_command.as_deref(),
                            }),
                        )
                        .map(Some)
                })
                .await
            }
        };
        let kept = match kept {
            Ok(kept) => kept,
            Err(error) => {
                release_name();
                return Err(error);
            }
        };
        gate_for_test("after-start-record");
        let installed = match started.install().await {
            Ok(installed) => installed,
            Err(error) => {
                release_name();
                let (store, removed) = (self.records.store().clone(), id.clone());
                let _ = api::blocking(move || store.delete(&removed, None)).await;
                return Err(error);
            }
        };
        let handle = self.records.managed(
            installed.agent().clone(),
            info.clone(),
            built_in.map(|cli| cli.name().to_owned()),
            kept.as_ref().map(|(prompt, _)| api::number(prompt)),
        );
        // A prompt holds the run's messages from before the agent is listed, so that none goes
        // ahead of it.
        let prompt = match kept {
            Some((prompt, owed)) => {
                let prompt = self.bus.open_prompt(&handle, prompt, owed.clone());
                // The text the actor charges is the text it will paste once the start settles.
                let place = installed.hold_for_prompt(prompt.text.clone()).await;
                Some((prompt, owed, place))
            }
            None => None,
        };
        let events = self.records.list([handle.clone()], held_name, || {
            handle.publish();
            installed.mark_listed()
        });
        let watch = prompt
            .as_ref()
            .and_then(|(prompt, ..)| prompt.watch.clone());
        self.bus.watch_creator(&handle, watch);
        self.follow_run(handle.clone(), events, false);
        let (prompt, result_message) = match prompt {
            Some((prompt, owed, place)) => {
                let message = prompt.message.clone();
                tokio::spawn(self.bus.clone().send_start_prompt(handle, prompt, place));
                (Some(message), owed)
            }
            None => (None, None),
        };
        let call = args
            .call_id
            .as_deref()
            .map(|call| format!(", call {call}"))
            .unwrap_or_default();
        log(
            "info",
            &format!(
                "#{} started #{}{call}{}",
                sender.from,
                info.agent_id,
                api::request_words(args.request_id.as_deref())
            ),
        );
        Ok(Started {
            agent: info,
            prompt,
            result_message,
            repeated: false,
        })
    }

    /// The environment agent `id`'s CLI started with, less what its rule added and what its entry's
    /// `env` set or removed (START-57), for a start its Facade Framework server asks for. A guest's
    /// is the one its hooks or server gave.
    pub(crate) async fn environment_of(
        &self,
        id: &str,
    ) -> Result<BTreeMap<String, String>, ErrorBody> {
        let unreadable = |why: String| {
            ErrorBody::new(
                Reason::Unavailable,
                format!("{id}'s environment is unavailable: {why}; no agent was started"),
            )
        };
        let agent = self.records.agent(id).ok_or_else(|| {
            ErrorBody::new(
                Reason::NotFound,
                format!("The agent this start acts for, {id}, is not listed"),
            )
        })?;
        if agent.is_guest() {
            return self.guests.environment(id).ok_or_else(|| {
                unreadable(
                    "its CLI has not supplied the environment through its session-start hook yet"
                        .into(),
                )
            });
        }
        if agent.exit().is_some() {
            return Err(unreadable("its CLI is not running".into()));
        }
        facade_base::task::blocking_in_place(|| {
            let environment = agent.runs()?.environment_for_child();
            environment.map_err(|why| unreadable(why.to_string()))
        })
    }

    pub(super) fn claim_session(
        &self,
        agent_id: &str,
        rule: &str,
        session: &str,
        show_owner: bool,
    ) -> Result<SessionClaim<'_>, ErrorBody> {
        let key = SessionKey {
            rule: rule.to_owned(),
            session: session.to_owned(),
        };
        let claimed_by = {
            let mut claims = self.claimed_sessions.lock().unwrap();
            match claims.entry(key.clone()) {
                Entry::Occupied(claim) => Some(claim.get().clone()),
                Entry::Vacant(claim) => {
                    claim.insert(agent_id.to_owned());
                    None
                }
            }
        };
        let in_use = |owner: &str| {
            let owner = (self.records.agent(owner))
                .filter(|_| show_owner)
                .and_then(|owner| self.network.agent_label(&owner).ok());
            let Some(owner) = owner else {
                return ErrorBody::refused("This session is already open in another agent.");
            };
            let mut error = ErrorBody::refused(session_open_in(&owner.name, &owner.address));
            error.data.agents.push(owner);
            error
        };
        if let Some(owner) = claimed_by {
            return Err(in_use(&owner));
        }
        let claim = SessionClaim { control: self, key };
        if let Some(owner) = self.records.agents().into_iter().find(|agent| {
            agent.id() != agent_id
                && agent.rule() == Some(rule)
                && agent.exit().is_none()
                && agent.info().session.as_deref() == Some(session)
        }) {
            return Err(in_use(owner.id()));
        }
        Ok(claim)
    }

    /// Renders instructions from the verified run's installed record and original creation source.
    pub(crate) fn instructions_for_current_run(
        &self,
        info: &ManagedAgent,
    ) -> Result<String, ErrorBody> {
        let source = facade_base::task::blocking_in_place(|| {
            self.records.store().launch_details(&info.agent_id)
        })
        .map_err(ErrorBody::internal)?
        .source;
        let (creator, creator_name) = self.recorded_creator(info);
        self.run_instructions(
            &info.agent_id,
            &info.cwd,
            info.yolo,
            source,
            creator.as_ref(),
            creator_name.as_deref(),
        )
    }

    pub(super) fn recorded_creator(
        &self,
        info: &ManagedAgent,
    ) -> (Option<AgentRef>, Option<String>) {
        let creator = info.creator.as_ref().map(|agent_id| AgentRef {
            agent_id: agent_id.clone(),
            machine_id: info
                .creator_machine_id
                .clone()
                .unwrap_or_else(|| self.records.machine_id().to_owned()),
        });
        let name = creator
            .as_ref()
            .filter(|creator| creator.machine_id == self.records.machine_id())
            .and_then(|creator| self.records.agent(&creator.agent_id))
            .map(|creator| creator.info().name);
        (creator, name)
    }

    /// What Facade Framework tells the model of a run of agent `id` about itself.
    pub(super) fn run_instructions(
        &self,
        id: &str,
        folder: &str,
        yolo: bool,
        source: Option<CreationSource>,
        creator: Option<&AgentRef>,
        creator_name: Option<&str>,
    ) -> Result<String, ErrorBody> {
        let reference = AgentRef {
            machine_id: self.records.machine_id().to_owned(),
            agent_id: id.to_owned(),
        };
        let machine = self.network.local_hello().name;
        let address = self.network.agent_address(&reference)?;
        let creator_address = creator
            .map(|creator| self.network.agent_address(creator))
            .transpose()?;
        let creator = match source {
            Some(CreationSource::Agent) => {
                creator_address.as_deref().map(|address| Creator::Agent {
                    address,
                    name: creator_name,
                })
            }
            Some(CreationSource::CommandLine) => Some(Creator::CommandLine),
            Some(CreationSource::VsCode) => Some(Creator::VsCode),
            None => None,
        };
        let run = ManagedRun {
            folder,
            machine: &machine,
            creator,
            yolo,
        };
        Ok(instructions::for_managed(&address, &run))
    }
}

fn not_listed(id: &str) -> ErrorBody {
    facade_base::test_points::mark_for_test("refused-mcp-hello");
    let message = format!("The agent this client acts for, {id}, is not listed");
    ErrorBody::new(Reason::NotFound, message)
}

#[cfg(test)]
mod tests {
    use facade_base::test_support::TestFolder;

    use super::*;
    use crate::records::api::Cancel;
    use crate::test_support::{MACHINE, add_earlier_start, control, repeated_start};

    /// Creates a `Control` for which request `r1` from the command line already started agent #a1.
    async fn control_after_a_start(folder: &Path) -> Arc<Control> {
        let control = control(folder).await;
        add_earlier_start(&control.records);
        control
    }

    /// Sends request `r1` again.
    async fn repeat(control: &Arc<Control>, folder: &Path) -> Result<wire::StartResult, ErrorBody> {
        let caller = Caller::Terminal {
            machine_id: MACHINE.into(),
        };
        let context = CallContext {
            cancel: Cancel::default(),
            deadline: None,
            incoming: None,
            progress: None,
        };
        control
            .start(&caller, repeated_start(folder), context)
            .await
    }

    /// DAPI-28. The client must not take this refusal as proof that no agent started.
    #[tokio::test]
    async fn a_repeated_start_is_an_internal_error_if_the_records_cannot_be_read() {
        let folder = TestFolder::new("repeated-start-unread");
        let control = control_after_a_start(&folder).await;
        let answer = repeat(&control, &folder).await.unwrap();
        assert!(answer.repeated);
        assert_eq!(answer.agent.reference.agent_id, "a1");

        let store = control.records.store();
        store.damage("ALTER TABLE agents RENAME TO lost");
        let error = repeat(&control, &folder).await.unwrap_err();
        assert!(
            error.message.starts_with("could not read a repeated start"),
            "{}",
            error.message
        );
        assert_eq!(error.data.reason, Reason::Internal);
    }

    /// DAPI-28. The daemon found the agent of the first request, so the client must not take this
    /// refusal as proof that no agent started.
    #[tokio::test]
    async fn a_repeated_start_is_an_internal_error_if_its_agent_cannot_be_described() {
        let folder = TestFolder::new("repeated-start-undescribed");
        let control = control_after_a_start(&folder).await;
        let store = control.records.store();
        store.damage("ALTER TABLE agents RENAME COLUMN session_name TO lost");
        let error = repeat(&control, &folder).await.unwrap_err();
        assert!(
            (error.message).starts_with("could not read the launch details of a1"),
            "{}",
            error.message
        );
        assert_eq!(error.data.reason, Reason::Internal);
    }
}
