//! The same-user relay socket and the process and session that establish its actor.

mod bindings;
use bindings::Ancestry;
pub(super) use bindings::Bindings;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use facade_base::api_v1::daemon::{self as wire, AgentKind};
use facade_base::model::agent::{AgentRef, AgentsUpdate, ManagedAgent};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::process::{ProcessIdentity, ProcessState};
use facade_base::{system, unix_process};
use facade_kernel::catalog::Cli;
use facade_kernel::mcp::{self as cli_mcp, NativeRelayHost};
use facade_kernel::project;
use facade_kernel::session;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::catalog::{self, catalog};
use crate::delivery::missing_reply_inbox;
use crate::guests::{GuestJoin, RelayProcess};
use crate::lifecycle::RelayLink;
use crate::machine_service::agent_caller;
use crate::mcp::{
    self, AcquirePresence, ActorIdentity, ActorServices, CatalogEvent, DiscoverClis, InboxAnswer,
    InboxOutput, Initialization, Relay, RelayHelloParams,
};
use crate::messages::{InboxRead, InboxSelection};
use crate::server::{Outbox, RelayHandshake, RelayLines, RelayResponse, WhenFull};
use crate::{Cancel, Daemon, api, blocking_in_place, log};
use facade_kernel::runtime::agent::{AgentHandle, ToolsStage};
use facade_kernel::runtime::runs::RunIdentity;

struct RelayEvidence {
    process: RelayProcess,
    env: BTreeMap<String, String>,
    cwd: Option<String>,
    guest_cli: Option<String>,
    reconnect: bool,
    actor: OnceLock<BoundActor>,
    authenticating: tokio::sync::Mutex<()>,
    verified_run: VerifiedRelayRun,
    /// The daemon has logged that this relay's run credential matches no run (SEC-19).
    unknown_credential_logged: AtomicBool,
    /// When the relay connected to the daemon.
    connected_at: tokio::time::Instant,
}

impl RelayEvidence {
    fn bound_actor(&self) -> Result<&BoundActor, ErrorBody> {
        self.actor
            .get()
            .ok_or_else(|| ErrorBody::internal("The relay has no verified caller"))
    }
}

struct BoundActor {
    reference: AgentRef,
    run: Option<(u64, u32)>,
}

struct CurrentActor {
    handle: AgentHandle,
    info: ManagedAgent,
}

enum RelayRole<T> {
    Managed(T),
    AwaitingSession,
    /// The relay has no recoverable binding. Its live process ancestry may still identify the CLI.
    MissingNativeBinding(Option<&'static Cli>),
    Guest,
    /// The relay presented a run credential that matches no run: never a Guest (SEC-19).
    UnknownCredential,
}

struct ManagedRun {
    current: CurrentActor,
    generation: u64,
}

/// A managed run whose process is a relay's ancestor.
struct RelayAncestor {
    cli: &'static Cli,
    run: u64,
    info: ManagedAgent,
    process: ProcessIdentity,
    version: u32,
}

type VerifiedRelayRun = watch::Sender<Option<(AgentHandle, u64)>>;

impl BoundActor {
    fn managed(run: &RunIdentity, machine_id: &str) -> Self {
        Self {
            reference: AgentRef {
                machine_id: machine_id.into(),
                agent_id: run.agent_id.clone(),
            },
            run: Some((run.run, run.process.pid)),
        }
    }

    fn identity(&self, handle: &AgentHandle) -> ActorIdentity {
        ActorIdentity {
            reference: self.reference.clone(),
            kind: if self.run.is_some() {
                AgentKind::Managed
            } else {
                AgentKind::Guest
            },
            receives_terminal_messages: self.run.is_some() && catalog::cli(handle.rule()).is_some(),
        }
    }

    fn current(&self, daemon: &Daemon, process: &RelayProcess) -> Result<CurrentActor, ErrorBody> {
        let unavailable = || ErrorBody::new(Reason::Unavailable, "This relay's run has ended");
        let handle = daemon
            .get_agent(&self.reference.agent_id)
            .ok_or_else(unavailable)?;
        let (generation, info) = handle.installed_record();
        let current = match self.run {
            Some((run, pid)) => {
                !info.guest
                    && generation == run
                    && info.pid == Some(pid)
                    && info.process == ProcessState::Running
                    && handle.exit().borrow().is_none()
            }
            None => {
                info.guest
                    && info.process == ProcessState::Running
                    && daemon.guests.member_of(process).as_ref() == Some(&self.reference.agent_id)
            }
        };
        current
            .then_some(CurrentActor { handle, info })
            .ok_or_else(unavailable)
    }
}

struct RelayConnection {
    daemon: Arc<Daemon>,
    relay: Arc<Relay>,
    process: RelayProcess,
    link: Arc<RelayLink>,
}

impl Daemon {
    pub(crate) async fn accept_relay(
        self: &Arc<Self>,
        params: Value,
        peer_pid: Option<u32>,
    ) -> Result<RelayHandshake, ErrorBody> {
        let process = relay_process(peer_pid)?;
        let hello = RelayHelloParams::decode(params)?;
        let link = self.lifecycle.relays.join()?;
        let (verified_run, mut run) = watch::channel(None);
        let evidence = Arc::new(RelayEvidence {
            process: process.clone(),
            env: hello
                .env()
                .iter()
                .filter(|(key, _)| !key.eq_ignore_ascii_case("FACADE_RUN_TOKEN"))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            cwd: hello.cwd().map(str::to_owned),
            guest_cli: hello
                .args()
                .windows(2)
                .find_map(|pair| (pair[0] == "--guest").then(|| pair[1].clone())),
            reconnect: hello.reconnect(),
            actor: OnceLock::new(),
            authenticating: tokio::sync::Mutex::new(()),
            verified_run,
            unknown_credential_logged: AtomicBool::new(false),
            connected_at: tokio::time::Instant::now(),
        });
        let relay = Arc::new(self.relay(hello, evidence));
        if relay.reconnect() {
            let relay = relay.clone();
            tokio::spawn(async move {
                relay
                    .hold_verified_presence(CatalogEvent::Reconnect, None)
                    .await;
            });
        }
        let lines = RelayConnection {
            daemon: self.clone(),
            relay,
            process,
            link: link.clone(),
        };
        Ok(RelayHandshake {
            answer: json!({ "relay": mcp::RELAY_CONTRACT, "request_context": true }),
            lines: Arc::new(lines),
            link,
            run_ended: Box::pin(async move {
                let verified = run
                    .wait_for(Option::is_some)
                    .await
                    .ok()
                    .and_then(|run| run.clone());
                if let Some((handle, number)) = verified {
                    run_ended(&handle, number).await;
                } else {
                    std::future::pending().await
                }
            }),
        })
    }

    fn relay(self: &Arc<Self>, hello: RelayHelloParams, evidence: Arc<RelayEvidence>) -> Relay {
        let (pid, birth) = (evidence.process.pid, evidence.process.birth.clone());
        let authenticate: mcp::verified::Authenticate = {
            let (daemon, evidence) = (self.clone(), evidence.clone());
            Box::new(
                move |credential: Option<&str>, meta: Option<&Value>, app: Option<&str>| {
                    let (daemon, evidence) = (daemon.clone(), evidence.clone());
                    Box::pin(async move {
                        let _authenticating = evidence.authenticating.lock().await;
                        let (current, acquire) =
                            match daemon.relay_run(&evidence, credential, meta).await? {
                                RelayRole::Managed(ManagedRun {
                                    current,
                                    generation,
                                }) => {
                                    let acquire =
                                        (!deferred_tool_list(&current.handle)).then(|| {
                                            prepare_tool_presence(
                                                current.handle.clone(),
                                                generation,
                                                ToolsStage::AssumedListed,
                                            )
                                        });
                                    (current, acquire)
                                }
                                RelayRole::AwaitingSession => return Err(native_session_mismatch()),
                                RelayRole::MissingNativeBinding(cli) => {
                                    return Err(native_reconnect_required(cli));
                                }
                                RelayRole::UnknownCredential => {
                                    return Err(unknown_credential(&evidence));
                                }
                                RelayRole::Guest => {
                                    if evidence.actor.get().is_none() {
                                        let id = daemon.join_relay_guest(&evidence, app).await?;
                                        let actor = BoundActor {
                                            reference: AgentRef {
                                                machine_id: daemon.machine_id.clone(),
                                                agent_id: id,
                                            },
                                            run: None,
                                        };
                                        evidence.actor.set(actor).ok();
                                    }
                                    (
                                        evidence
                                            .bound_actor()?
                                            .current(&daemon, &evidence.process)?,
                                        None,
                                    )
                                }
                            };
                        let identity = evidence.bound_actor()?.identity(&current.handle);
                        Ok(mcp::verified::AuthenticatedActor { identity, acquire })
                    })
                },
            )
        };
        let call: mcp::verified::ActorCall = {
            let (daemon, evidence) = (self.clone(), evidence.clone());
            Box::new(
                move |reference: &AgentRef,
                      call: wire::DaemonCall,
                      control,
                      cancel,
                      stop_accepted| {
                    let (daemon, evidence) = (daemon.clone(), evidence.clone());
                    Box::pin(async move {
                        call.authorize(wire::ClientKind::Mcp)?;
                        if let Some(error) = daemon.lifecycle.draining() {
                            return Err(error);
                        }
                        let actor = attached_actor(&evidence.actor, reference)
                            .map_err(api::project_error)?;
                        let CurrentActor { handle, info } = actor
                            .current(&daemon, &evidence.process)
                            .map_err(api::project_error)?;
                        let project_guest_reply = match &call {
                            wire::DaemonCall::AgentSend(args) if info.guest => args
                                .reply_to
                                .as_ref()
                                .zip(project::project_host(catalog(), &info.cli))
                                .map(|(reply, managed_cli)| {
                                    (api::project_error(missing_reply_inbox(reply)), managed_cli)
                                }),
                            _ => None,
                        };
                        let caller = agent_caller(&info);
                        drop(info);
                        let calling = daemon.call_with_result(
                            &caller,
                            call,
                            WhenFull::Refuse,
                            cancel,
                            control,
                            stop_accepted,
                        );
                        let Some((run, _)) = actor.run else {
                            let result = calling.await;
                            if let (Some((missing, managed_cli)), Err(error)) =
                                (&project_guest_reply, &result)
                                && error == missing
                            {
                                blocking_in_place(|| {
                                    daemon.log_project_guest_reply(
                                        &evidence,
                                        &reference.agent_id,
                                        managed_cli,
                                    )
                                });
                            }
                            return result;
                        };
                        let tools = if deferred_tool_list(&handle) {
                            None
                        } else {
                            handle.hold_tools_connection(run, ToolsStage::AssumedListed)
                        };
                        let Some(tools) = tools else {
                            return calling.await;
                        };
                        tokio::pin!(calling);
                        tokio::select! {
                            result = &mut calling => result,
                            () = run_ended(&handle, run) => {
                                drop(tools);
                                calling.await
                            }
                        }
                    })
                },
            )
        };
        let read_inbox: mcp::verified::ReadInbox = {
            let (daemon, evidence) = (self.clone(), evidence.clone());
            Box::new(
                move |reference: &AgentRef, read: InboxRead, cancel: Cancel, output| {
                    let (daemon, evidence) = (daemon.clone(), evidence.clone());
                    Box::pin(async move {
                        let actor = attached_actor(&evidence.actor, reference)?;
                        daemon
                            .read_relay_inbox(actor, &evidence, read, cancel, output)
                            .await
                    })
                },
            )
        };
        let discover_clis: DiscoverClis = {
            let (daemon, evidence) = (self.clone(), evidence.clone());
            Box::new(move |reference, machines, deadline| {
                let (daemon, evidence) = (daemon.clone(), evidence.clone());
                Box::pin(async move {
                    let actor = attached_actor(&evidence.actor, reference)
                        .and_then(|actor| actor.current(&daemon, &evidence.process));
                    match actor {
                        Ok(current) => {
                            daemon
                                .relay_clis(current.info, machines, deadline.into())
                                .await
                        }
                        Err(error) => machines
                            .iter()
                            .filter(|machine| machine.status == wire::QueryStatus::Answered)
                            .map(|machine| (machine.machine_id.clone(), Err(error.message.clone())))
                            .collect(),
                    }
                })
            })
        };
        let managed_instructions: mcp::verified::ManagedInstructions = {
            let daemon = self.clone();
            let evidence = evidence.clone();
            Box::new(move |credential, meta| {
                let (daemon, evidence) = (daemon.clone(), evidence.clone());
                Box::pin(async move {
                    let role = {
                        let _authenticating = evidence.authenticating.lock().await;
                        daemon.relay_run(&evidence, credential, meta).await?
                    };
                    let RelayRole::Managed(ManagedRun {
                        current: CurrentActor { handle, info },
                        generation,
                    }) = role
                    else {
                        return Ok(Initialization {
                            instructions: None,
                            acquire: None,
                        });
                    };
                    let (instructions, handle) =
                        if catalog::cli(handle.rule()).is_some_and(cli_mcp::instructs_by_hook) {
                            // MCP-2, START-5: The run's own channel supplies its instructions.
                            (Some(String::new()), handle)
                        } else {
                            let instructions =
                                blocking_in_place(|| daemon.instructions_for_current_run(&info))?;
                            let current = evidence
                                .bound_actor()?
                                .current(&daemon, &evidence.process)?;
                            (Some(instructions), current.handle)
                        };
                    let acquire = deferred_tool_list(&handle).then(|| {
                        prepare_tool_presence(handle, generation, ToolsStage::Initialized)
                    });
                    Ok(Initialization {
                        instructions,
                        acquire,
                    })
                })
            })
        };
        let ready: mcp::verified::Ready = {
            let daemon = self.clone();
            Box::new(move |credential, meta, event| {
                let (daemon, evidence) = (daemon.clone(), evidence.clone());
                Box::pin(async move {
                    let role = {
                        let _authenticating = evidence.authenticating.lock().await;
                        daemon.relay_run(&evidence, credential, meta).await?
                    };
                    let RelayRole::Managed(ManagedRun {
                        current: CurrentActor { handle, .. },
                        generation,
                    }) = role
                    else {
                        return Ok(None);
                    };
                    // A relay can reconnect before a CLI that defers its catalog has listed its
                    // tools. Its reconnect is a live initializer; the run's state knows whether
                    // the CLI listed them.
                    let stage = match event {
                        CatalogEvent::Listed => ToolsStage::Listed,
                        CatalogEvent::Reconnect if deferred_tool_list(&handle) => {
                            ToolsStage::Initialized
                        }
                        CatalogEvent::Reconnect => ToolsStage::AssumedListed,
                    };
                    Ok(Some(prepare_tool_presence(handle, generation, stage)))
                })
            })
        };
        let services = ActorServices {
            authenticate,
            call,
            read_inbox,
            managed_instructions,
            ready,
        };
        Relay::of_verified(hello, pid, birth, services).with_cli_discovery(discover_clis)
    }

    async fn read_relay_inbox(
        &self,
        actor: &BoundActor,
        evidence: &RelayEvidence,
        read: InboxRead,
        cancel: Cancel,
        output: Option<InboxOutput>,
    ) -> Result<InboxAnswer, ErrorBody> {
        let CurrentActor {
            handle,
            info: ManagedAgent { guest, .. },
        } = actor.current(self, &evidence.process)?;
        let machines = self.machine_identities()?;
        let project = |page: &facade_base::model::message::MessagesSnapshot, room| {
            let render = if page.messages.iter().any(|message| message.result.is_some()) {
                let mut render = page.clone();
                for message in &mut render.messages {
                    if let Some(result) = &message.result {
                        message.text = crate::delivery::render_start_result(result, &machines)?;
                    }
                }
                Some(render)
            } else {
                None
            };
            let (count, projected) =
                mcp::project_inbox(render.as_ref().unwrap_or(page), &self.machine_id, &machines)?;
            // The delivery lock covers projection and recording the returned messages together.
            actor.current(self, &evidence.process)?;
            if let Some(output) = &output {
                output.prepare(count, projected, room)
            } else {
                Ok(InboxSelection::ready(count, InboxAnswer::Page(projected)))
            }
        };
        let owner = &actor.reference.agent_id;
        let read = self
            .messages
            .read_inbox(owner, guest, read, cancel, project);
        if let Some((run, _)) = actor.run {
            let mut exit = handle.exit();
            tokio::select! {
                biased;
                _ = exit.wait_for(|exit| exit.is_some() || handle.run() != run) => {
                    Err(ErrorBody::new(Reason::Unavailable, "This relay's run has ended"))
                }
                result = read => result,
            }
        } else {
            read.await
        }
    }

    async fn relay_clis(
        self: &Arc<Self>,
        info: ManagedAgent,
        machines: &[wire::MachineQuery],
        deadline: tokio::time::Instant,
    ) -> BTreeMap<String, Result<Vec<String>, String>> {
        let online = self.network.machines();
        let caller = agent_caller(&info);
        let mut jobs = tokio::task::JoinSet::new();
        for machine in machines
            .iter()
            .filter(|machine| machine.status == wire::QueryStatus::Answered)
        {
            let local = machine.machine_id == self.machine_id;
            if !local
                && !online.iter().any(|known| {
                    known.machine_id == machine.machine_id
                        && known.state == wire::MachineState::Online
                })
            {
                continue;
            }
            let daemon = self.clone();
            let machine = machine.machine_id.clone();
            let caller = caller.clone();
            let managed_folder = (!info.guest).then(|| info.cwd.clone());
            let agent_id = info.agent_id.clone();
            jobs.spawn(async move {
                let lookup = async {
                    if local {
                        let environment = if managed_folder.is_some() {
                            daemon.environment_of(&agent_id).await?
                        } else {
                            BTreeMap::new()
                        };
                        daemon.cli_list(managed_folder, environment).await
                    } else {
                        let value = daemon
                            .network_call::<wire::CliList>(
                                &machine,
                                &caller,
                                wire::CliListArgs::default(),
                                Some(
                                    deadline.saturating_duration_since(tokio::time::Instant::now()),
                                ),
                            )
                            .await?;
                        facade_base::jsonrpc::decode_arguments::<wire::CliListResult>(value)
                    }
                };
                let result = match tokio::time::timeout_at(deadline, lookup).await {
                    Err(_) => Err("The CLI lookup did not finish in time.".into()),
                    Ok(Err(error)) => Err(error.message),
                    Ok(Ok(result)) => match result.settings_problem {
                        Some(problem) => Err(problem),
                        None => Ok(result
                            .clis
                            .into_iter()
                            .filter(|cli| cli.available)
                            .map(|cli| cli.cli)
                            .collect()),
                    },
                };
                (machine, result)
            });
        }
        let mut results = BTreeMap::new();
        while let Some(result) = jobs.join_next().await {
            if let Ok((machine, result)) = result {
                results.insert(machine, result);
            }
        }
        results
    }

    /// Resolves or establishes the same actor from initialize, catalog and tools.
    /// The caller holds the evidence's authentication lock while it may establish an actor.
    async fn relay_run(
        &self,
        evidence: &RelayEvidence,
        credential: Option<&str>,
        meta: Option<&Value>,
    ) -> Result<RelayRole<ManagedRun>, ErrorBody> {
        if let Some(actor) = evidence.actor.get() {
            let current = actor.current(self, &evidence.process)?;
            let Some((generation, pid)) = actor.run else {
                return Ok(RelayRole::Guest);
            };
            if credential.is_none() {
                let proof = blocking_in_place(|| {
                    self.native_relay_run(
                        evidence,
                        meta,
                        [current.handle.clone()],
                        &mut Ancestry::new(&evidence.process),
                    )
                })?;
                if !matches!(proof, RelayRole::Managed(run)
                    if run.agent_id == actor.reference.agent_id
                        && run.run == generation && run.process.pid == pid)
                {
                    return Ok(RelayRole::AwaitingSession);
                }
            }
            return Ok(RelayRole::Managed(ManagedRun {
                current,
                generation,
            }));
        }
        if self.guests.member_of(&evidence.process).is_some() {
            return Ok(RelayRole::Guest);
        }
        let began = facade_base::perf_now!();
        let (proof, needs_binding) = match credential {
            Some(credential) => (
                self.runs
                    .verify_credential(credential)
                    .await?
                    .map_or(RelayRole::UnknownCredential, RelayRole::Managed),
                false,
            ),
            None => blocking_in_place(|| self.prove_native_relay(evidence, meta))?,
        };
        let run = match proof {
            RelayRole::Managed(run) => run,
            RelayRole::AwaitingSession => return Ok(RelayRole::AwaitingSession),
            RelayRole::MissingNativeBinding(cli) => {
                return Ok(RelayRole::MissingNativeBinding(cli));
            }
            RelayRole::Guest => return Ok(RelayRole::Guest),
            RelayRole::UnknownCredential => return Ok(RelayRole::UnknownCredential),
        };
        let actor = BoundActor::managed(&run, &self.machine_id);
        let current = actor.current(self, &evidence.process)?;
        if needs_binding {
            blocking_in_place(|| self.relay_bindings.remember(&evidence.process, &run))?;
        }
        if evidence.reconnect && credential.is_none() {
            facade_base::perf_count!(
                if needs_binding {
                    "relay.native.legacy_reconnect_ns"
                } else {
                    "relay.native.saved_reconnect_ns"
                },
                facade_base::perf::now_ns().saturating_sub(began)
            );
        }
        evidence.actor.set(actor).ok();
        current
            .handle
            .note_relay_connected(run.run, evidence.connected_at);
        evidence
            .verified_run
            .send_replace(Some((current.handle.clone(), run.run)));
        Ok(RelayRole::Managed(ManagedRun {
            current,
            generation: run.run,
        }))
    }

    /// A saved binding names the only possible run. A relay from the pre-binding store may
    /// establish its original run once, after the same live proof as a newly opened connection.
    fn prove_native_relay(
        &self,
        evidence: &RelayEvidence,
        meta: Option<&Value>,
    ) -> Result<(RelayRole<RunIdentity>, bool), ErrorBody> {
        let mut ancestry = Ancestry::new(&evidence.process);
        if let Some(saved) = self
            .relay_bindings
            .table()
            .find(&ancestry.relay)
            .map_err(|_| native_session_mismatch())?
        {
            let proof = self.native_relay_run(
                evidence,
                meta,
                self.get_agent(&saved.agent_id),
                &mut ancestry,
            )?;
            let proof = match proof {
                RelayRole::Managed(run)
                    if run.agent_id == saved.agent_id && run.process == saved.process =>
                {
                    RelayRole::Managed(run)
                }
                _ => RelayRole::AwaitingSession,
            };
            return Ok((proof, false));
        }
        if evidence.reconnect {
            let candidates = self.relay_bindings.legacy_candidates(&mut ancestry);
            let proof = self.native_relay_run(
                evidence,
                meta,
                candidates.iter().filter_map(|(id, _)| self.get_agent(id)),
                &mut ancestry,
            )?;
            return Ok(match proof {
                RelayRole::Managed(run)
                    if candidates
                        .iter()
                        .any(|(id, process)| *id == run.agent_id && *process == run.process) =>
                {
                    (RelayRole::Managed(run), true)
                }
                RelayRole::AwaitingSession => (RelayRole::AwaitingSession, false),
                _ => {
                    let cli = self.relay_cli(&mut ancestry);
                    (RelayRole::MissingNativeBinding(cli), false)
                }
            });
        }
        self.native_relay_run(evidence, meta, self.agents(), &mut ancestry)
            .map(|proof| (proof, true))
    }

    fn native_relay_run(
        &self,
        evidence: &RelayEvidence,
        meta: Option<&Value>,
        candidates: impl IntoIterator<Item = AgentHandle>,
        ancestry: &mut Ancestry,
    ) -> Result<RelayRole<RunIdentity>, ErrorBody> {
        let mut role = RelayRole::Guest;
        for handle in candidates {
            let Some(RelayAncestor {
                cli,
                run,
                info,
                process,
                version,
            }) = self.relay_ancestor(&handle, ancestry)?
            else {
                continue;
            };
            let version_matches = match version {
                2 => legacy_run_matches(evidence, &info),
                3 => true,
                _ => false,
            };
            if !matches!(role, RelayRole::Guest) {
                return Ok(RelayRole::AwaitingSession);
            }
            role = if version_matches
                && native_session_matches(cli, &info, &process, &ancestry.relay, meta)?
            {
                RelayRole::Managed(RunIdentity {
                    agent_id: info.agent_id,
                    process,
                    run,
                })
            } else {
                RelayRole::AwaitingSession
            };
        }
        Ok(role)
    }

    /// The run of `handle`, where its committed process is the relay's live ancestor at the end of
    /// the chain its CLI declares. It says nothing of the session the relay serves.
    fn relay_ancestor(
        &self,
        handle: &AgentHandle,
        ancestry: &mut Ancestry,
    ) -> Result<Option<RelayAncestor>, ErrorBody> {
        let (run, info) = handle.installed_record();
        if info.guest || info.process != ProcessState::Running {
            return Ok(None);
        }
        let Some(cli) = catalog::cli(handle.rule()) else {
            return Ok(None);
        };
        let Some(chain) = cli_mcp::native_chain(cli) else {
            return Ok(None);
        };
        ancestry.read_through(chain.len() + 1);
        let Some(managed) = ancestry.parents.get(chain.len()) else {
            return Ok(None);
        };
        if info.pid != Some(managed.pid) {
            return Ok(None);
        }
        let Some(kept) = self
            .store
            .relay_run(&info.agent_id)
            .map_err(ErrorBody::internal)?
        else {
            return Ok(None);
        };
        if kept.process != *managed
            || !chain
                .iter()
                .zip(ancestry.parents[..chain.len()].iter().rev())
                .all(|(expected, observed)| native_host_matches(expected, observed, managed))
        {
            return Ok(None);
        }
        Ok(Some(RelayAncestor {
            cli,
            run,
            info,
            process: kept.process,
            version: kept.version,
        }))
    }

    /// The CLI that started a relay without a binding, where its live ancestors show it.
    fn relay_cli(&self, ancestry: &mut Ancestry) -> Option<&'static Cli> {
        self.agents()
            .into_iter()
            .find_map(|handle| self.relay_ancestor(&handle, ancestry).ok().flatten())
            .map(|ancestor| ancestor.cli)
    }

    /// Explains a project Guest, when it joins and when a linked reply misses its inbox, if its
    /// relay is descended from a managed run in the same project.
    fn log_project_guest_reply(&self, evidence: &RelayEvidence, guest: &str, managed_cli: &Cli) {
        let (Some(cwd), Some(home)) = (
            evidence.cwd.as_deref(),
            system::env_var(&evidence.env, "FACADE_HOME"),
        ) else {
            return;
        };
        let parents = unix_process::ancestors(evidence.process.pid);
        let managed = self.agent_infos().into_iter().find(|info| {
            !info.guest
                && info.cli == managed_cli.name()
                && info.cwd == cwd
                && info.process == ProcessState::Running
                && info.pid.is_some_and(|pid| {
                    parents.contains(&pid)
                        && self
                            .store
                            .relay_run(&info.agent_id)
                            .ok()
                            .flatten()
                            .is_some_and(|kept| {
                                kept.process.pid == pid
                                    && unix_process::birth(pid).ok().flatten().as_ref()
                                        == Some(&kept.process.birth)
                            })
                })
        });
        if let Some(managed) = managed
            && let Some(why) = project::guest_reply(managed_cli, Path::new(cwd), Path::new(home))
        {
            log(
                "warn",
                &format!("#{}: {why} (Guest #{guest})", managed.agent_id),
            );
        }
    }

    async fn join_relay_guest(
        self: &Arc<Self>,
        evidence: &RelayEvidence,
        app: Option<&str>,
    ) -> Result<String, ErrorBody> {
        let _joining = self.guests.joining().await;
        let join = GuestJoin {
            process: evidence.process.clone(),
            app: app
                .map(|name| name.trim_matches(facade_base::settings::is_space))
                .filter(|name| !name.is_empty() && !name.chars().any(char::is_control))
                .map(str::to_owned),
            cwd: evidence.cwd.clone(),
            env: evidence.env.clone(),
        };
        if let Some(id) = self.guests.member_of(&evidence.process) {
            self.guests.register_join(&id, join);
            return Ok(id);
        }
        let id = self.records.next_id().await?;
        let names = crate::command_line::settings_names();
        let name = self.reserve_name(names.as_deref()).await?;
        let (info, record) = join.info(&id, &name);
        let info = self.project_guest(info);
        if let Err(err) = self.guests.keep_member(&record, info.yolo) {
            self.records.release_name(&name);
            return Err(err);
        }
        {
            let mut agents = self.agents.lock().unwrap();
            agents.insert(id.clone(), AgentHandle::guest(info.clone()));
            self.records.release_name(&name);
        }
        self.guests.register_join(&id, join);
        if let Some(managed_cli) = project::project_host(catalog(), &info.cli) {
            blocking_in_place(|| self.log_project_guest_reply(evidence, &id, managed_cli));
        }
        let _ = self.changes.send(AgentsUpdate::Updated {
            agent: Box::new(info),
        });
        Ok(id)
    }
}

fn native_host_matches(
    expected: &NativeRelayHost,
    observed: &ProcessIdentity,
    managed: &ProcessIdentity,
) -> bool {
    let executable = |process| unix_process::executable(process).ok().flatten();
    cli_mcp::native_host_matches(expected, executable(observed).as_deref(), || {
        executable(managed)
    })
}

fn native_session_matches(
    cli: &Cli,
    info: &ManagedAgent,
    managed: &ProcessIdentity,
    relay: &ProcessIdentity,
    meta: Option<&Value>,
) -> Result<bool, ErrorBody> {
    cli_mcp::native_session_matches(
        cli,
        info.session.as_deref(),
        || unix_process::environment(relay).ok().flatten(),
        |session, env| cli_mcp::session_evidence(cli, session, env, meta),
        |id| {
            let Some(managed_env) = unix_process::environment(managed).ok().flatten() else {
                return Ok(false);
            };
            let Some(started_at) = unix_process::started_at(managed).ok().flatten() else {
                return Ok(false);
            };
            session::is_live(
                cli,
                Path::new(&info.cwd),
                &managed_env,
                id,
                managed.pid,
                started_at,
            )
        },
    )
}

fn legacy_run_matches(evidence: &RelayEvidence, info: &ManagedAgent) -> bool {
    project::legacy_run_matches(
        &evidence.env,
        evidence.guest_cli.as_deref(),
        info,
        catalog(),
    )
}

async fn run_ended(handle: &AgentHandle, run: u64) {
    let mut exit = handle.exit();
    let _ = exit
        .wait_for(|exit| exit.is_some() || handle.run() != run)
        .await;
}

fn deferred_tool_list(agent: &AgentHandle) -> bool {
    catalog::cli(agent.rule()).is_some_and(cli_mcp::defers_tool_list)
}

fn prepare_tool_presence(agent: AgentHandle, run: u64, stage: ToolsStage) -> AcquirePresence {
    Box::new(move || {
        agent
            .hold_tools_connection(run, stage)
            .map(|connection| Box::new(connection) as mcp::PresenceLease)
    })
}

fn attached_actor<'a>(
    bound: &'a OnceLock<BoundActor>,
    reference: &AgentRef,
) -> Result<&'a BoundActor, ErrorBody> {
    bound
        .get()
        .filter(|actor| &actor.reference == reference)
        .ok_or_else(|| ErrorBody::refused("The relay has no verified caller"))
}

impl RelayLines for RelayConnection {
    fn take(&self, line: &[u8], arrived: Instant, outbox: &Outbox) -> Option<RelayResponse> {
        self.relay
            .take(line, arrived, outbox.clone(), self.link.clone())
    }

    fn settle_cancelled(&self) -> mcp::verified::ActorFuture<'_, ()> {
        Box::pin(self.relay.settle_cancelled())
    }

    fn ended(&self, closing_answered: bool) {
        self.relay.close_presence();
        if !closing_answered && let Some(id) = self.daemon.guests.end_member(&self.process) {
            self.daemon.end_listed_guest(&id);
        }
    }
}

fn native_session_mismatch() -> ErrorBody {
    ErrorBody::refused("This request does not match the relay's managed session")
}

fn native_reconnect_required(cli: Option<&Cli>) -> ErrorBody {
    // Recovery guidance for a lost native binding (MCP-6, SEC-25).
    let command = cli
        .and_then(|cli| Some((cli.display_name(), cli_mcp::reconnect_hint(Some(cli))?)))
        .map(|(name, command)| format!(" ({name}: {command})"))
        .unwrap_or_default();
    ErrorBody::refused(format!(
        "request refused because Facade Framework no longer recognizes this MCP connection. Reload \
         the Facade Framework MCP server in your CLI{command}. Or run 'facade stop AGENT' and then \
         'facade resume -d AGENT'"
    ))
}

/// The refusal of a tool call from a relay whose run credential matches no run (SEC-19), logged
/// once for the relay and never with the credential. Its MCP handshake and tool list answer as a
/// Guest's do, but it never joins as one.
fn unknown_credential(evidence: &RelayEvidence) -> ErrorBody {
    if !evidence
        .unknown_credential_logged
        .swap(true, Ordering::Relaxed)
    {
        log(
            "warn",
            &format!(
                "the relay of process {} presented a run credential that matches no run; its tool calls are refused",
                evidence.process.pid
            ),
        );
    }
    ErrorBody::refused(
        "This relay credential matches no run in this Facade Framework instance; the request was \
         not executed. The run may have ended and been removed, or the relay may have reached a \
         different data folder. Start or resume the agent again. An MCP server without \
         --run-credential connects as a guest",
    )
}

fn relay_process(peer_pid: Option<u32>) -> Result<RelayProcess, ErrorBody> {
    let unread = || ErrorBody::invalid_argument("The relay's process cannot be read");
    let pid = peer_pid.ok_or_else(unread)?;
    let birth = blocking_in_place(|| unix_process::birth(pid))
        .ok()
        .flatten()
        .ok_or_else(unread)?;
    Ok(RelayProcess { pid, birth })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MCP-6: only a relay known to be of a CLI with a reload command is told that command.
    #[test]
    fn a_lost_binding_names_the_reload_command_of_a_known_cli_only() {
        let message = |cli: Option<&str>| native_reconnect_required(catalog::cli(cli)).message;
        assert_eq!(
            message(Some("qoder")),
            "request refused because Facade Framework no longer recognizes this MCP connection. \
             Reload the Facade Framework MCP server in your CLI (Qoder: /mcp reload). Or run \
             'facade stop AGENT' and then 'facade resume -d AGENT'"
        );
        for unnamed in [None, Some("claude")] {
            assert_eq!(
                message(unnamed),
                "request refused because Facade Framework no longer recognizes this MCP \
                 connection. Reload the Facade Framework MCP server in your CLI. Or run \
                 'facade stop AGENT' and then 'facade resume -d AGENT'"
            );
        }
    }
}
