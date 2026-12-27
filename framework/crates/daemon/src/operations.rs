//! The agent operations that join several parts of the daemon: start, resume, remove, rename, and
//! the environment an agent's CLI started with. Each keeps the order the parts are called in
//! (docs/framework/islands/architecture.md): the number before the process, the process before the
//! record, the record before the actor and the list, and the transaction before the list changes.

use std::collections::{BTreeMap, hash_map::Entry};
use std::sync::Arc;

use facade_base::api_v1::daemon::Caller;
use facade_base::instructions::{self, Creator, ManagedRun};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::process::ProcessState;
use facade_base::{model::agent::AgentRef, model::message::MessageRef};
use facade_base::{
    model::agent::{ManagedAgent, ManagedAgentState, ToolsState},
    model::machine::location_id,
    model::message::{Message, Sender},
};
use facade_kernel::launch::LaunchOrigin;
use facade_kernel::runtime::{self, Launch};
use std::path::Path;
use tokio::sync::watch;

use crate::agents::AgentHandle;
use crate::command_line::{self, Configured};
use crate::lifecycle::Work;
use crate::messages::{self, OwedResult, PromptWatch};
use crate::startup_slots::{StartupSlot, StartupWait};
use crate::store::{AgentRecord, CreationSource, InitialLaunch, RelayRunRecord, RemovalCause};
use crate::windows::Destination;
use crate::{
    Cancel, Daemon, StartKey, agent_number, an_hour_ago, blocking, effect_time_left, gate_for_test,
    log, pause_for_test,
};

/// The launch note of a child kept at YOLO off by the agent that started it (SEC-9).
const YOLO_OFF_FOR_CREATOR: &str = "YOLO is off for this run because the agent that started it \
    has YOLO off, overriding this machine's setting.";

/// The CLI rule and session ID on this machine.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct SessionKey {
    rule: String,
    session: String,
}

struct SessionClaim<'a> {
    daemon: &'a Daemon,
    key: SessionKey,
}

impl Drop for SessionClaim<'_> {
    fn drop(&mut self) {
        self.daemon
            .claimed_sessions
            .lock()
            .unwrap()
            .remove(&self.key);
    }
}

pub(crate) struct StartOrigin {
    pub(crate) caller: Caller,
    pub(crate) sender: Sender,
    pub(crate) launch: LaunchOrigin,
    pub(crate) unattended: bool,
    pub(crate) deadline: Option<std::time::Instant>,
    pub(crate) wait: StartupWait,
}

struct AdmittedStart {
    origin: StartOrigin,
    slot: StartupSlot,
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
            window_id: None,
            request_id,
        }
    }
}
/// A start's answer, once it has one.
/// Launch options resolved by the daemon before reserving a run.
pub(crate) struct StartRequest {
    pub(crate) cli: String,
    pub(crate) args: Vec<String>,
    pub(crate) folder: Option<String>,
    pub(crate) worktree: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) prompt: Option<String>,
    pub(crate) env: BTreeMap<String, String>,
    /// `env` came from this machine's login shell rather than from a terminal.
    pub(crate) from_login_shell: bool,
    pub(crate) cols: u16,
    pub(crate) rows: u16,
    pub(crate) colors: facade_screen::TerminalColors,
    pub(crate) call_id: Option<String>,
    pub(crate) result_message_id: Option<String>,
    pub(crate) result_message_machine_id: Option<String>,
    pub(crate) request_id: Option<String>,
}

#[derive(Clone)]
pub(crate) struct Started {
    pub(crate) agent: ManagedAgent,
    pub(crate) prompt: Option<facade_base::model::message::Message>,
    pub(crate) result_message_id: Option<String>,
    pub(crate) result_message_machine_id: Option<String>,
    pub(crate) repeated: bool,
}

pub(crate) struct RestartRequest {
    pub(crate) env: BTreeMap<String, String>,
    /// `env` came from this machine's login shell rather than from a terminal.
    pub(crate) from_login_shell: bool,
    pub(crate) unattended: bool,
    pub(crate) cols: u16,
    pub(crate) rows: u16,
    /// None keeps the colors the agent's screen already has.
    pub(crate) colors: Option<facade_screen::TerminalColors>,
    pub(crate) wait: StartupWait,
}

pub(crate) type StartAnswer = Option<Result<Started, ErrorBody>>;

/// A start under way with a request ID: the calls that repeat it meanwhile get its answer. It
/// lets go of its key once it answers, or ends without one; the record keeps the ID from then on.
struct StartUnderWay {
    daemon: Arc<Daemon>,
    key: StartKey,
    answer: watch::Sender<StartAnswer>,
}

impl StartUnderWay {
    fn answer(&self, answer: Result<Started, ErrorBody>) {
        self.daemon.starting.lock().unwrap().remove(&self.key);
        self.answer.send_replace(Some(answer));
    }
}

impl Drop for StartUnderWay {
    fn drop(&mut self) {
        self.daemon.starting.lock().unwrap().remove(&self.key);
    }
}

/// How a log line names a call's request ID, where it has one.
pub(crate) fn request_words(request_id: Option<&str>) -> String {
    request_id
        .map(|id| format!(", request {id}"))
        .unwrap_or_default()
}

/// Refuses a request ID that is not 1 to 200 characters.
pub(crate) fn check_request_id(request_id: &str) -> Result<(), ErrorBody> {
    let count = request_id.chars().count();
    if (1..=200).contains(&count) {
        return Ok(());
    }
    Err(ErrorBody::invalid_argument(format!(
        "request_id must contain 1 to 200 characters; received {count}"
    )))
}

impl Daemon {
    /// The listed agents, in number order.
    pub(crate) fn agents(&self) -> Vec<AgentHandle> {
        let mut agents: Vec<AgentHandle> = self.agents.lock().unwrap().values().cloned().collect();
        agents.sort_by_key(|agent| agent_number(agent.id()));
        agents
    }

    /// The listed agents' records, in number order.
    pub(crate) fn agent_infos(&self) -> Vec<ManagedAgent> {
        self.agents().iter().map(AgentHandle::info).collect()
    }

    /// The agent with ID `id`, if it is listed.
    pub(crate) fn get_agent(&self, id: &str) -> Option<AgentHandle> {
        self.agents.lock().unwrap().get(id).cloned()
    }

    /// Reserves a default name without querying other machines. Checks local reservations, running
    /// agents here and the agent lists already received from connected machines (LIFE-9).
    pub(crate) fn reserve_name(&self, names: Option<&[String]>) -> String {
        let mut taken = self.remote_agents.lock().unwrap().running_names();
        let agents = self.agents.lock().unwrap();
        taken.extend(agents.values().filter_map(|agent| {
            let info = agent.info();
            (info.process == ProcessState::Running).then_some(info.name)
        }));
        self.records.reserve_active_name(&taken, names)
    }

    /// Starts and installs a managed run, with the same request key on retries.
    pub(crate) async fn start(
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
        check_request_id(&request_id)?;
        let key = origin.key(request_id.clone());
        let from = origin.sender.from.clone();
        let under_way = {
            let mut starting = self.starting.lock().unwrap();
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
                effect_time_left(origin.deadline)?;
                let (answer, answered) = watch::channel(None);
                starting.insert(key.clone(), answered);
                Ok(StartUnderWay {
                    daemon: self.clone(),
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
                "The original start ended without a result. Check the destination's agent list before starting another agent",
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
        let since = an_hour_ago();
        let found = crate::blocking_in_place(|| self.store.find_start(key, &since))
            .map_err(ErrorBody::internal)?;
        let Some(kept) = found else {
            return Ok(None);
        };
        let Some(agent) = self.get_agent(&kept.agent_id) else {
            return Ok(None);
        };
        Ok(Some(Started {
            agent: agent.info(),
            prompt: kept
                .prompt
                .and_then(|number| self.messages.message(&format!("m{number}"))),
            result_message_machine_id: kept
                .result
                .as_ref()
                .map(|reference| reference.machine_id.clone()),
            result_message_id: kept.result.map(|reference| reference.message_id),
            repeated: true,
        }))
    }

    /// One start: its CLI's entry, model, effort and prompt checked first, then its worktree made
    /// where it asks for one, then its CLI started there (DAPI-20, LIFE-34, LIFE-35). A start that fails after making
    /// its worktree says that the worktree stays.
    async fn start_once(
        self: &Arc<Self>,
        args: StartRequest,
        mut origin: StartOrigin,
        session: Option<String>,
    ) -> Result<Started, ErrorBody> {
        effect_time_left(origin.deadline)?;
        gate_for_test("before-start-run");
        let by_model = origin.launch == LaunchOrigin::Agent;
        let reservation = if by_model {
            Some(
                self.startup_slots
                    .acquire(true, std::mem::take(&mut origin.wait), &self.lifecycle)
                    .await?,
            )
        } else {
            None
        };
        let (settings, mut configured, destination) =
            self.check_local_start(&args, by_model).await?;
        if session.is_some() {
            command_line::check_session(&configured)?;
        }
        effect_time_left(origin.deadline)?;
        let slot = match reservation {
            Some(slot) => slot,
            None => {
                self.startup_slots
                    .acquire(false, std::mem::take(&mut origin.wait), &self.lifecycle)
                    .await?
            }
        };
        effect_time_left(origin.deadline)?;
        let Some(_starting) = self.lifecycle.begin(Work::Start) else {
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
        let made = self
            .windows
            .create_local_worktree(Path::new(&destination.cwd), &branch)
            .await?;
        let start = async {
            configured.find_program(&made.path, &settings, &args.env, args.from_login_shell)?;
            let destination = Destination {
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

    pub(crate) async fn start_saved_session(
        self: &Arc<Self>,
        args: StartRequest,
        origin: StartOrigin,
        session: String,
    ) -> Result<Started, ErrorBody> {
        self.start_once(args, origin, Some(session)).await
    }

    async fn check_local_start(
        &self,
        args: &StartRequest,
        by_model: bool,
    ) -> Result<(facade_base::settings::Settings, Configured, Destination), ErrorBody> {
        let folder = args
            .folder
            .as_deref()
            .ok_or_else(|| ErrorBody::internal("Could not resolve the starting folder"))?;
        crate::service::check_size(args.cols, args.rows)?;
        let settings = command_line::read_settings()?;
        let mut configured = command_line::configure(&settings, args, folder, by_model)?;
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
        crate::windows::preflight(Path::new(folder), args.worktree.as_deref()).await?;
        let destination = Destination {
            cwd: folder.to_string(),
            location_id: location_id(folder),
        };
        configured.find_program(
            &destination.cwd,
            &settings,
            &args.env,
            args.from_login_shell,
        )?;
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
        let folder = destination.cwd;
        let location = destination.location_id;
        if session.is_none() {
            configured
                .check_launch_version(&self.runtime, &folder, effect_time_left(origin.deadline)?)
                .await?;
            effect_time_left(origin.deadline)?;
        }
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
        let reservation = self.runtime.reserve();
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
                Some(crate::api::agent_ref(agent.clone())),
                crate::api::agent_ref(root.clone()),
            ),
            _ => (
                None,
                AgentRef {
                    machine_id: self.machine_id.clone(),
                    agent_id: id.clone(),
                },
            ),
        };
        let sender = &origin.sender;
        let given = args
            .name
            .as_deref()
            .map(|name| name.trim_matches(facade_base::settings::is_space))
            .filter(|name| !name.is_empty());
        let name = match given {
            Some(name) => name.to_string(),
            None => self.reserve_name(settings.names.as_deref()),
        };
        let release_name = || {
            if given.is_none() {
                self.records.release_name(&name);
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
                let launch = Launch {
                    id: &id,
                    built_in,
                    words: &configured.options.args,
                    program: configured.program.as_deref(),
                    plain_program: &args.cli,
                    inherited: configured.env.clone(),
                    entry_variables: configured.entry_variables(),
                    cwd: &folder,
                    origin: origin.launch,
                    unattended: origin.unattended,
                    yolo,
                    session: session.as_deref(),
                    notes,
                    instructions,
                    cols: args.cols,
                    rows: args.rows,
                    colors: Some(args.colors),
                    slot: Box::new(slot),
                };
                self.runtime.start(reservation, launch).await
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
            machine_id: self.machine_id.clone(),
            windows: Vec::new(),
            location_source_window: None,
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
            creator_stop: false,
            rule: built_in.map(|cli| cli.name().to_owned()),
            session: info.session.clone(),
            windows: info.windows.clone(),
            location_source_window: info.location_source_window.clone(),
            creator: info.creator.clone(),
            creator_machine_id: info.creator_machine_id.clone(),
            start_machine_id: origin.caller.machine_id().to_string(),
            start_window_id: None,
            root: root.agent_id,
            root_machine_id: root.machine_id,
            yolo,
            request_id: args.request_id.clone(),
            prompt: None,
            location_id: info.location_id.clone(),
        };
        // The prompt is committed with the record, so that a start answered with it never loses
        // it; its delivery time begins once the CLI's tools connected or will not.
        let store = self.store.clone();
        let source = origin.source();
        let options = configured.saved_options();
        let launch_command = run.launch_command.clone();
        let relay = RelayRunRecord {
            process: run.process.clone(),
            version: 3,
            digest: run.credential,
        };
        let kept = match args.prompt.clone() {
            None => {
                blocking(move || {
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
                    from_machine_id: (origin.caller.machine_id() != self.machine_id)
                        .then(|| origin.caller.machine_id().to_string()),
                    from_window: None,
                    ..crate::delivery::pending_message(sender.clone(), &id, text, None, None)
                };
                let owes = creator.is_some();
                let reserved = args
                    .result_message_machine_id
                    .clone()
                    .zip(args.result_message_id.clone())
                    .map(|(machine_id, message_id)| MessageRef {
                        machine_id,
                        message_id,
                    });
                blocking(move || {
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
        let (runs, events) = match started.install().await {
            Ok((runs, events, _)) => (runs, events),
            Err(error) => {
                release_name();
                let (store, removed) = (self.store.clone(), id.clone());
                let _ = blocking(move || store.delete(&removed, an_hour_ago)).await;
                return Err(error);
            }
        };
        let handle = AgentHandle::new(
            runs.clone(),
            info.clone(),
            built_in.map(|cli| cli.name().to_owned()),
            kept.as_ref().map(|(prompt, _)| messages::number(prompt)),
        );
        // A prompt holds the run's messages from before the agent is listed, so that none goes
        // ahead of it.
        let mut watch_prompt = None;
        let prompt = match kept {
            Some((mut prompt, owed)) => {
                let owes = owed.clone().map(|reference| {
                    let agent = handle.clone();
                    let started_prompt = PromptWatch::new(messages::number(&prompt));
                    watch_prompt = Some(started_prompt.clone());
                    OwedResult::new(reference, started_prompt, move || {
                        agent.prompt_result_facts()
                    })
                });
                let settled = self.messages.deliver_prompt(prompt.clone(), owes);
                if prompt.from_name.is_none() && prompt.from_machine_id.is_none() {
                    prompt.from_name = self.get_agent(&prompt.from).map(|agent| agent.info().name);
                }
                // The text the actor charges is the text it will paste once the start settles.
                let text = self.message_text(&prompt);
                let place = runs.hold_for_prompt(text.clone()).await;
                Some((prompt, owed, settled, place, text))
            }
            None => None,
        };
        {
            let mut agents = self.agents.lock().unwrap();
            agents.insert(id.clone(), handle.clone());
            release_name();
            handle.publish(&self.changes);
            runs.listed();
        }
        self.watch_creator(&handle, watch_prompt);
        self.follow_run(handle.clone(), events, false);
        let (prompt, result) = match prompt {
            Some((prompt, owed, settled, place, text)) => {
                let (daemon, sent) = (self.clone(), prompt.clone());
                tokio::spawn(daemon.send_start_prompt(handle, sent, text, settled, place));
                (Some(prompt), owed)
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
                request_words(args.request_id.as_deref())
            ),
        );
        Ok(Started {
            agent: info,
            prompt,
            result_message_machine_id: result
                .as_ref()
                .map(|reference| reference.machine_id.clone()),
            result_message_id: result.map(|reference| reference.message_id),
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
        let agent = self.get_agent(id).ok_or_else(|| {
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
        let cli = crate::catalog::cli(agent.rule());
        crate::blocking_in_place(|| {
            let read = agent.runs()?.environment();
            let read = read.map_err(|err| unreadable(err.to_string()))?;
            let environment = self.runtime.creator_environment(read, cli);
            environment.map_err(|why| unreadable(why.into()))
        })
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
        let stop = match self.accept_stop(agent, Some(caller), &Cancel::default(), None) {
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
            return Err(runtime::agent_stopped(agent.id()));
        }
        self.remove_stopped(agent, RemovalCause::Removed).await
    }

    /// Expires stopped records under the same run lock that protects a resume.
    pub(crate) async fn expire_agents(self: &Arc<Self>, before: &str) {
        let expired =
            |agent: &AgentHandle| agent.exit().is_some_and(|exit| exit.at.as_str() < before);
        for agent in self.agents().into_iter().filter(expired) {
            let _changing = agent.lock_run_change().await;
            if expired(&agent)
                && self.get_agent(agent.id()).is_some()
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
        let runs = agent.runs()?;
        runs.run_over().await?;
        let (store, deleted) = (self.store.clone(), id.clone());
        blocking(move || store.delete_listed(&deleted, cause, an_hour_ago)).await?;
        pause_for_test("after-record-delete");
        if self.agents.lock().unwrap().remove(&id).is_some() {
            agent.removed(&self.changes);
        }
        runs.remove().await;
        // The transaction deleted the inbox already: nothing to tell watchers.
        self.messages.drop_inbox(&id, Vec::new());
        Ok(())
    }

    fn claim_session(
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
            let message = if show_owner {
                let reference = AgentRef {
                    agent_id: owner.to_owned(),
                    machine_id: self.machine_id.clone(),
                };
                let address = self.agent_address(&reference).unwrap_or_else(|_| {
                    facade_base::address::selector::format_agent_address(
                        &reference.agent_id,
                        &facade_base::address::selector::exact_machine_selector(
                            &reference.machine_id,
                        ),
                    )
                });
                format!(
                    "{rule} session {session} is in use by {address}; stop that agent before resuming the session"
                )
            } else {
                format!("{rule} session {session} is already in use")
            };
            let error = ErrorBody::refused(message);
            if show_owner && let Some(agent) = self.get_agent(owner) {
                self.with_agent_error(&agent, error)
            } else {
                error
            }
        };
        if let Some(owner) = claimed_by {
            return Err(in_use(&owner));
        }
        let claim = SessionClaim { daemon: self, key };
        if let Some(owner) = self.agents().into_iter().find(|agent| {
            agent.id() != agent_id
                && agent.rule() == Some(rule)
                && agent.exit().is_none()
                && agent.info().session.as_deref() == Some(session)
        }) {
            return Err(in_use(owner.id()));
        }
        Ok(claim)
    }

    /// Resumes an ended agent in its recorded folder and session. An overlapping request returns
    /// the current record if a new run was installed while it waited.
    pub(crate) async fn resume(
        self: &Arc<Self>,
        agent: &AgentHandle,
        args: RestartRequest,
    ) -> Result<ManagedAgent, ErrorBody> {
        let id = agent.id().to_string();
        let unavailable = |message: String| ErrorBody::new(Reason::Unavailable, message);
        let busy = || unavailable(format!("Agent {id} is running or already resuming"));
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
        if self.get_agent(&id).is_none() {
            return Err(ErrorBody::new(
                Reason::NotFound,
                format!("Agent {id} is no longer listed"),
            ));
        }
        let (installed, info) = agent.installed_record();
        if installed != when_called {
            return Ok(info);
        }
        let Some(_starting) = self.lifecycle.begin(Work::Start) else {
            return Err(unavailable(
                "Facade Framework is shutting down; resume the agent after it is available".into(),
            ));
        };
        let Some(rule_name) = agent.rule() else {
            return Err(unavailable(format!(
                "{id} was not started by a CLI rule, so Facade Framework cannot resume it"
            )));
        };
        let cli = (crate::catalog::catalog().get(rule_name))
            .map_err(|error| unavailable(format!("cannot resume the agent because {error}")))?
            .ok_or_else(|| {
                unavailable(format!("{id}'s CLI rule {rule_name} is not in this build"))
            })?;
        let no_saved_session = || {
            unavailable(format!(
                "{id} has no session to resume yet; the CLI has not saved one, which can happen before its first turn"
            ))
        };
        let runs = agent.runs()?;
        let mut unsaved = runs.has_unsaved_session().await;
        let renews = facade_kernel::session::renews_unsaved_session(cli);
        if info.session.is_none() && !(unsaved && renews) {
            if unsaved {
                return Err(no_saved_session());
            }
            return Err(unavailable(format!(
                "{id} has no recorded session to resume"
            )));
        }
        let _session_claim = (info.session.as_deref())
            .map(|session| self.claim_session(&id, rule_name, session, true))
            .transpose()?;
        if !std::path::Path::new(&info.cwd).is_dir() {
            return Err(unavailable(format!(
                "The folder {} no longer exists",
                info.cwd
            )));
        }
        // A resume is a new launch: YOLO and the entry come from the settings file as it is now,
        // the entry of the same kind as the agent ran (LIFE-24, LIFE-25, SET-16).
        let settings = command_line::read_settings()?;
        let yolo = settings.yolo;
        let details = crate::blocking_in_place(|| self.store.launch_details(&id))
            .map_err(ErrorBody::internal)?;
        let options = details.options.ok_or_else(|| {
            ErrorBody::internal(format!("The saved launch options for {id} are unavailable"))
        })?;
        let resumed = command_line::resume_entry(
            &settings,
            cli,
            &info.cli,
            &info.cwd,
            &args.env,
            args.from_login_shell,
            options,
        )?;
        let find = || {
            crate::blocking_in_place(|| {
                crate::resume::saved_session(agent, cli, &info, &resumed.env, &resumed.words)
            })
        };
        if !unsaved && facade_kernel::session::requires_saved_session(cli) {
            unsaved = find()?.is_none();
            if unsaved && !renews {
                return Err(no_saved_session());
            }
        } else if !unsaved && renews && !runs.names_session_file(cli, info.session.as_deref()) {
            // No hook said where the CLI keeps the session. If the last run gave it as a new one,
            // the CLI's history tells whether it was saved. A session that the CLI reported or
            // resumed was, and a history that cannot be read leaves that to the CLI.
            let command = crate::blocking_in_place(|| self.store.launch_command(&id))
                .map_err(ErrorBody::internal)?;
            let given = (command.as_deref().zip(info.session.as_deref())).is_some_and(
                |(command, session)| facade_kernel::session::starts_session(cli, command, session),
            );
            unsaved = given && matches!(find(), Ok(None));
        }
        // LIFE-24: a conversation that never began has nothing to resume, so the CLI starts a new
        // session, with a new ID.
        let session = info.session.clone().filter(|_| !(unsaved && renews));
        let slot = self
            .startup_slots
            .acquire(false, args.wait, &self.lifecycle)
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
        let started = runs
            .resume(Launch {
                id: &id,
                built_in: Some(cli),
                words: &resumed.words,
                program: resumed.program.as_deref(),
                plain_program: cli.name(),
                inherited: resumed.env.clone(),
                entry_variables: resumed.entry_variables.clone(),
                cwd: &info.cwd,
                origin: LaunchOrigin::Person,
                unattended: args.unattended,
                yolo,
                session: session.as_deref(),
                notes: Vec::new(),
                instructions,
                cols: args.cols,
                rows: args.rows,
                colors: args.colors,
                slot: Box::new(slot),
            })
            .await?;
        gate_for_test("before-restart-commit");
        let (store, committed) = (self.store.clone(), id.clone());
        let started_at = facade_base::time::iso_now();
        let run = started.facts();
        let (process, digest) = (run.process.clone(), run.credential);
        let launch_command = run.launch_command.clone();
        blocking(move || {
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
        let (_, events, status) = started.install().await?;
        {
            let _agents = self.agents.lock().unwrap();
            runs.listed();
        }
        self.follow_run(agent.clone(), events, false);
        Ok(agent.info_at(&status))
    }

    /// Renders instructions from the verified run's installed record and original creation source.
    pub(super) fn instructions_for_current_run(
        &self,
        info: &ManagedAgent,
    ) -> Result<String, ErrorBody> {
        let source = crate::blocking_in_place(|| self.store.launch_details(&info.agent_id))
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

    fn recorded_creator(&self, info: &ManagedAgent) -> (Option<AgentRef>, Option<String>) {
        let creator = info.creator.as_ref().map(|agent_id| AgentRef {
            agent_id: agent_id.clone(),
            machine_id: info
                .creator_machine_id
                .clone()
                .unwrap_or_else(|| self.machine_id.clone()),
        });
        let name = creator
            .as_ref()
            .filter(|creator| creator.machine_id == self.machine_id)
            .and_then(|creator| self.get_agent(&creator.agent_id))
            .map(|creator| creator.info().name);
        (creator, name)
    }

    /// What Facade Framework tells the model of a run of agent `id` about itself.
    fn run_instructions(
        &self,
        id: &str,
        folder: &str,
        yolo: bool,
        source: Option<CreationSource>,
        creator: Option<&AgentRef>,
        creator_name: Option<&str>,
    ) -> Result<String, ErrorBody> {
        let reference = AgentRef {
            machine_id: self.machine_id.clone(),
            agent_id: id.to_owned(),
        };
        let machine = self.network.local_hello().name;
        let address = self.agent_address(&reference)?;
        let creator_address = creator
            .map(|creator| self.agent_address(creator))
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

    /// Renames an agent and returns its record. A blank name gets a default name, as a start
    /// without one does (LIFE-9, LIFE-19).
    pub(crate) async fn rename(
        self: &Arc<Self>,
        agent: &AgentHandle,
        name: &str,
    ) -> Result<(ManagedAgent, String), ErrorBody> {
        let id = agent.id().to_string();
        let name = name.trim_matches(facade_base::settings::is_space);
        let reserved = name.is_empty();
        let name = match name {
            "" => self.reserve_name(command_line::settings_names().as_deref()),
            name => name.to_string(),
        };
        if agent.is_guest() {
            let renamed = crate::blocking_in_place(|| {
                let agents = self.agents.lock().unwrap();
                let gone = || ErrorBody::new(Reason::NotFound, "The guest is no longer connected");
                let guest = agents.get(&id).ok_or_else(gone)?;
                let previous = guest.info().name;
                if !self
                    .store
                    .guest_table()
                    .rename_guest(&id, &name)
                    .map_err(ErrorBody::internal)?
                {
                    return Err(gone());
                }
                Ok((guest.rename(name.clone(), &self.changes), previous))
            });
            if reserved {
                self.records.release_name(&name);
            }
            return renamed;
        }
        let _changing = agent.lock_run_change().await;
        let previous = agent.info().name;
        let (store, saved, saving) = (self.store.clone(), id.clone(), name.clone());
        let renamed = blocking(move || store.rename(&saved, &saving)).await;
        let renamed = renamed.map(|()| agent.rename(name.clone(), &self.changes));
        if reserved {
            self.records.release_name(&name);
        }
        renamed.map(|info| (info, previous))
    }
}

#[cfg(test)]
mod tests {
    use facade_base::model::agent::AgentsUpdate;
    use facade_base::test_support::TestFolder;

    use super::*;
    use crate::agents::tests::{MACHINE, daemon, exit_with, pixel, run_over};

    /// An agent whose record the store does not delete stays as it was: listed, with its screen.
    #[tokio::test]
    async fn an_agent_whose_record_is_not_deleted_stays_listed_with_its_screen() {
        let folder = TestFolder::new("removal-refused-by-store");
        let daemon = daemon(&folder).await;
        let (agent, _cli) = pixel(&daemon, None, false).await;
        let screen = folder.join("framework").join("screens").join("a1");
        daemon.runtime.report_exit("a1", exit_with(0));
        run_over(&agent).await;
        assert!(screen.is_dir());

        let caller = Caller::Terminal {
            machine_id: MACHINE.into(),
        };
        let mut published = daemon.changes.subscribe();
        daemon.store.set_read_only(true);
        let refused = daemon.remove(&agent, &caller).await;
        assert_eq!(refused.unwrap_err().data.reason, Reason::Internal);
        assert!(daemon.get_agent("a1").is_some());
        assert!(screen.is_dir());
        while let Ok(update) = published.try_recv() {
            assert!(matches!(update, AgentsUpdate::Updated { .. }), "{update:?}");
        }

        daemon.store.set_read_only(false);
        daemon.remove(&agent, &caller).await.unwrap();
        assert!(daemon.get_agent("a1").is_none());
        assert!(!screen.exists());
    }
}
