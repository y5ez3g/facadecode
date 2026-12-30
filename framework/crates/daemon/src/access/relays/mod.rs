//! The same-user relay socket and the process and session that establish its actor.

mod bindings;
use bindings::Ancestry;
pub(super) use bindings::Bindings;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use facade_base::api_v1::{self, daemon as wire, from_json};
use facade_base::model::agent::{AgentRef, ManagedAgent};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::{agent::AgentKind, machine::CliListResult};
use facade_base::process::{self, ProcessIdentity, ProcessState};
use facade_base::task::blocking_in_place;
use facade_base::test_points::mark_for_test;
use facade_kernel::interface::Cli;
use facade_kernel::interface::tools::{NativeRelay, RelayOwner};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::access::Access;
use crate::access::calls::CallResult;
use crate::access::mcp::{
    self, AcquirePresence, ActorFuture, ActorIdentity, ActorServices, AuthenticatedActor,
    InboxAnswer, InboxOutput, Relay, RelayEvent, RelayHelloParams, VerifiedRun,
};
use crate::access::server::{Outbox, RelayHandshake, RelayLines, RelayResponse, WhenFull};
use crate::bus::{InboxRead, InboxSelection, SendControl, render_start_result};
use crate::control::GuestJoin;
use crate::errors::project_error;
use crate::network::{StopNotice, agent_caller};
use crate::records::{AgentHandle, RelayLink, log};
use crate::request::Cancel;
use facade_kernel::runtime::{RunId, RunIdentity};

struct RelayEvidence {
    process: ProcessIdentity,
    env: BTreeMap<String, String>,
    cwd: Option<String>,
    reconnect: bool,
    actor: OnceLock<BoundActor>,
    authenticating: tokio::sync::Mutex<()>,
    /// Whether the daemon has already waited on this connection for runs that were starting
    /// (START-4).
    waited_for_starts: AtomicBool,
    verified_run: VerifiedRelayRun,
    /// The daemon has logged that this relay's run credential matches no run (SEC-19).
    unknown_credential_logged: AtomicBool,
    /// Whether the relay disconnected without answering `closing`. If this flag is set when the daemon
    /// tries to register the Guest, it skips registration and removes the Guest from the agent list
    /// (SEC-26).
    disconnected: AtomicBool,
    /// When the relay connected to the daemon.
    connected_at: tokio::time::Instant,
}

impl RelayEvidence {
    fn bound_actor(&self) -> Result<&BoundActor, ErrorBody> {
        self.actor
            .get()
            .ok_or_else(|| ErrorBody::internal("The relay has no verified caller"))
    }

    /// Builds a request for this relay to join as a Guest. `app` is the name supplied by the
    /// relay's client.
    fn guest_join(&self, app: Option<&str>) -> GuestJoin {
        GuestJoin {
            process: self.process.clone(),
            app: app
                .map(|name| name.trim_matches(facade_base::model::space::is_space))
                .filter(|name| !name.is_empty() && !name.chars().any(char::is_control))
                .map(str::to_owned),
            cwd: self.cwd.clone(),
            env: self.env.clone(),
            reconnect: self.reconnect,
        }
    }
}

/// The actor bound to a relay. For a managed run, the binding also includes the run's generation
/// and the CLI's process ID.
struct BoundActor {
    identity: ActorIdentity,
    run: Option<(RunId, u32)>,
}

struct CurrentActor {
    handle: AgentHandle,
    info: ManagedAgent,
}

enum RelayRole<T> {
    Managed(T),
    AwaitingSession,
    /// The relay has no recoverable binding.
    MissingNativeBinding,
    Guest,
    /// The relay presented a run credential that matches no run: never a Guest (SEC-19).
    UnknownCredential,
}

struct ManagedRun {
    current: CurrentActor,
    generation: RunId,
}

/// A managed run that may own the relay because its CLI process is an ancestor of the relay.
struct RelayAncestor {
    run: RunId,
    info: ManagedAgent,
    process: ProcessIdentity,
    owner: RelayOwner,
}

type VerifiedRelayRun = watch::Sender<Option<(AgentHandle, RunId)>>;

impl BoundActor {
    fn managed(access: &Access, run: &RunIdentity) -> Self {
        let agent = access.records.agent(&run.agent_id);
        let cli = agent.and_then(|agent| crate::records::cli_if_valid(agent.rule()));
        Self {
            identity: ActorIdentity {
                reference: AgentRef {
                    machine_id: access.records.machine_id().to_owned(),
                    agent_id: run.agent_id.clone(),
                },
                kind: AgentKind::Managed,
                receives_terminal_messages: cli.is_some(),
            },
            run: Some((run.run, run.process.pid)),
        }
    }

    fn guest(access: &Access, agent_id: String) -> Self {
        Self {
            identity: ActorIdentity {
                reference: AgentRef {
                    machine_id: access.records.machine_id().to_owned(),
                    agent_id,
                },
                kind: AgentKind::Guest,
                receives_terminal_messages: false,
            },
            run: None,
        }
    }

    fn current(
        &self,
        access: &Access,
        process: &ProcessIdentity,
    ) -> Result<CurrentActor, ErrorBody> {
        let unavailable = || ErrorBody::new(Reason::Unavailable, "This relay's run has ended");
        let id = &self.identity.reference.agent_id;
        let handle = access.records.agent(id).ok_or_else(unavailable)?;
        let (generation, info) = handle.installed_record();
        let current = match self.run {
            Some((run, pid)) => {
                !info.guest
                    && generation == Some(run)
                    && info.pid == Some(pid)
                    && info.process == ProcessState::Running
                    && info.exit.is_none()
            }
            None => {
                info.guest
                    && info.process == ProcessState::Running
                    && access.control.guest_of(process).as_ref() == Some(id)
            }
        };
        current
            .then_some(CurrentActor { handle, info })
            .ok_or_else(unavailable)
    }
}

/// Daemon services for one relay. They act on behalf of the actor identified by the relay's
/// evidence.
struct RelayServices {
    access: Arc<Access>,
    evidence: RelayEvidence,
}

struct RelayConnection {
    relay: Arc<Relay>,
    services: Arc<RelayServices>,
    link: Arc<RelayLink>,
}

impl Access {
    pub(super) async fn accept_relay(
        self: &Arc<Self>,
        params: Value,
        peer_pid: Option<u32>,
    ) -> Result<RelayHandshake, ErrorBody> {
        let process = relay_process(peer_pid)?;
        let hello = RelayHelloParams::decode(params)?;
        let link = self.records.lifecycle().relays.join()?;
        let (verified_run, mut run) = watch::channel(None);
        let evidence = RelayEvidence {
            process: process.clone(),
            env: hello
                .env()
                .iter()
                .filter(|(key, _)| !key.eq_ignore_ascii_case("FACADE_RUN_TOKEN"))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            cwd: hello.cwd().map(str::to_owned),
            reconnect: hello.reconnect(),
            actor: OnceLock::new(),
            authenticating: tokio::sync::Mutex::new(()),
            waited_for_starts: AtomicBool::new(false),
            verified_run,
            unknown_credential_logged: AtomicBool::new(false),
            disconnected: AtomicBool::new(false),
            connected_at: tokio::time::Instant::now(),
        };
        let services = Arc::new(RelayServices {
            access: self.clone(),
            evidence,
        });
        let relay = Arc::new(Relay::of_verified(hello, process, services.clone()));
        if relay.reconnect() {
            let relay = relay.clone();
            tokio::spawn(async move {
                relay
                    .hold_verified_presence(RelayEvent::Reconnected, None)
                    .await;
            });
        }
        let lines = RelayConnection {
            relay,
            services,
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
                if let Some((handle, run)) = verified {
                    handle.wait_for_exit(run).await;
                } else {
                    std::future::pending().await
                }
            }),
        })
    }

    async fn read_relay_inbox(
        &self,
        evidence: &RelayEvidence,
        read: InboxRead,
        cancel: Cancel,
        output: Option<InboxOutput>,
    ) -> Result<InboxAnswer, ErrorBody> {
        let actor = evidence.bound_actor()?;
        let handle = actor.current(self, &evidence.process)?.handle;
        let machines = self.network.machine_identities()?;
        let project = |page: &facade_base::model::message::MessagesSnapshot, room| {
            let render = if page.messages.iter().any(|message| message.result.is_some()) {
                let mut render = page.clone();
                for message in &mut render.messages {
                    if let Some(result) = &message.result {
                        message.text = render_start_result(result, &machines)?;
                    }
                }
                Some(render)
            } else {
                None
            };
            let (count, projected) = mcp::project_inbox(
                render.as_ref().unwrap_or(page),
                self.records.machine_id(),
                &machines,
            )?;
            // The delivery lock covers projection and recording the returned messages together.
            actor.current(self, &evidence.process)?;
            if let Some(output) = &output {
                output.prepare(count, projected, room)
            } else {
                Ok(InboxSelection::ready(count, InboxAnswer::Page(projected)))
            }
        };
        let owner = &actor.identity.reference.agent_id;
        let read = self.bus.read_inbox(owner, read, cancel, project);
        if let Some((run, _)) = actor.run {
            tokio::select! {
                biased;
                () = handle.wait_for_exit(run) => {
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
            let local = machine.machine_id == self.records.machine_id();
            if !local
                && !online.iter().any(|known| {
                    known.machine_id == machine.machine_id
                        && known.state == wire::MachineState::Online
                })
            {
                continue;
            }
            let access = self.clone();
            let machine = machine.machine_id.clone();
            let caller = caller.clone();
            let managed_folder = (!info.guest).then(|| info.cwd.clone());
            let agent_id = info.agent_id.clone();
            jobs.spawn(async move {
                let lookup = async {
                    if local {
                        let environment = if managed_folder.is_some() {
                            access.control.environment_of(&agent_id).await?
                        } else {
                            BTreeMap::new()
                        };
                        access.control.list_clis(managed_folder, environment).await
                    } else {
                        let value = access
                            .network
                            .call::<wire::CliList>(
                                &machine,
                                &caller,
                                wire::CliListArgs::default(),
                                Some(
                                    deadline.saturating_duration_since(tokio::time::Instant::now()),
                                ),
                            )
                            .await?;
                        from_json::<CliListResult>(value)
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
                        meta,
                        [current.handle.clone()],
                        &mut Ancestry::new(&evidence.process),
                    )
                })?;
                if !matches!(proof, RelayRole::Managed(run)
                    if run.agent_id == actor.identity.reference.agent_id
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
        if self.control.guest_of(&evidence.process).is_some() {
            return Ok(RelayRole::Guest);
        }
        let began = facade_base::perf_now!();
        let (proof, needs_binding) = match credential {
            Some(credential) => (
                self.control
                    .verify_credential(credential)
                    .await?
                    .map_or(RelayRole::UnknownCredential, RelayRole::Managed),
                false,
            ),
            None => {
                let mut proof = blocking_in_place(|| self.prove_native_relay(evidence, meta))?;
                if matches!(proof.0, RelayRole::Guest)
                    && !evidence.waited_for_starts.swap(true, Ordering::Relaxed)
                    && blocking_in_place(|| self.may_be_below_keeper(&evidence.process))
                {
                    // The relay's agent may still be starting or may have been listed since the
                    // first check. Later requests on this connection do not wait again.
                    self.control.starts_settled().await;
                    proof = blocking_in_place(|| self.prove_native_relay(evidence, meta))?;
                }
                proof
            }
        };
        let run = match proof {
            RelayRole::Managed(run) => run,
            RelayRole::AwaitingSession => return Ok(RelayRole::AwaitingSession),
            RelayRole::MissingNativeBinding => return Ok(RelayRole::MissingNativeBinding),
            RelayRole::Guest => return Ok(RelayRole::Guest),
            RelayRole::UnknownCredential => return Ok(RelayRole::UnknownCredential),
        };
        let actor = BoundActor::managed(self, &run);
        let current = actor.current(self, &evidence.process)?;
        if needs_binding {
            self.relay_bindings.remember(&evidence.process, &run)?;
        }
        if evidence.reconnect && credential.is_none() {
            facade_base::perf_count!(
                "relay.native.saved_reconnect_ns",
                facade_base::perf::now_ns().saturating_sub(began)
            );
        }
        evidence.actor.set(actor).ok();
        current
            .handle
            .runs()?
            .note_relay_connected(run.run, evidence.connected_at);
        evidence
            .verified_run
            .send_replace(Some((current.handle.clone(), run.run)));
        Ok(RelayRole::Managed(ManagedRun {
            current,
            generation: run.run,
        }))
    }

    /// Whether the keeper is or could be an ancestor of `relay`. The keeper starts every run. This
    /// check also returns `true` if the daemon does not know the keeper's process ID or cannot trace
    /// the full chain of parent processes.
    fn may_be_below_keeper(&self, relay: &ProcessIdentity) -> bool {
        let keeper = self.control.keeper();
        keeper.is_none_or(|keeper| Ancestry::new(relay).may_include(keeper.pid))
    }

    /// SEC-25. Checks the native relay against the run named in its saved binding. If the relay
    /// reconnects without a binding, the daemon refuses its calls.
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
            let proof =
                self.native_relay_run(meta, self.records.agent(&saved.agent_id), &mut ancestry)?;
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
            return Ok((RelayRole::MissingNativeBinding, false));
        }
        self.native_relay_run(meta, self.records.agents(), &mut ancestry)
            .map(|proof| (proof, true))
    }

    fn native_relay_run(
        &self,
        meta: Option<&Value>,
        candidates: impl IntoIterator<Item = AgentHandle>,
        ancestry: &mut Ancestry,
    ) -> Result<RelayRole<RunIdentity>, ErrorBody> {
        let mut role = RelayRole::Guest;
        for handle in candidates {
            let Some(RelayAncestor {
                run,
                info,
                process,
                owner,
            }) = self.relay_ancestor(&handle, meta, ancestry)?
            else {
                continue;
            };
            if !matches!(role, RelayRole::Guest) {
                return Ok(RelayRole::AwaitingSession);
            }
            role = if owner == RelayOwner::Run {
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

    /// Returns the candidate run for `handle` if its recorded CLI process is a live ancestor of the
    /// relay. Returns `None` if the driver determines that another program started the relay.
    /// `meta` is the `_meta` field of the call forwarded by the relay.
    fn relay_ancestor(
        &self,
        handle: &AgentHandle,
        meta: Option<&Value>,
        ancestry: &mut Ancestry,
    ) -> Result<Option<RelayAncestor>, ErrorBody> {
        let (Some(run), info) = handle.installed_record() else {
            return Ok(None);
        };
        if info.guest || info.process != ProcessState::Running {
            return Ok(None);
        }
        let Some(cli) = crate::records::cli_if_valid(handle.rule()) else {
            return Ok(None);
        };
        let Some(at) = info.pid.and_then(|pid| ancestry.position(pid)) else {
            return Ok(None);
        };
        let Some(kept) = self
            .records
            .agent_table()
            .relay_run(&info.agent_id)
            .map_err(ErrorBody::internal)?
        else {
            return Ok(None);
        };
        if kept.process != ancestry.parents[at] {
            return Ok(None);
        }
        let helpers: Vec<_> = ancestry.parents[..at].iter().rev().cloned().collect();
        let owner = cli.relay_owner(&NativeRelay {
            helpers: &helpers,
            cli: &kept.process,
            relay: &ancestry.relay,
            folder: Path::new(&info.cwd),
            session: info.session.as_deref(),
            meta,
        })?;
        if owner == RelayOwner::Other {
            return Ok(None);
        }
        Ok(Some(RelayAncestor {
            run,
            info,
            process: kept.process,
            owner,
        }))
    }
}

fn prepare_tool_presence(agent: AgentHandle, run: RunId) -> AcquirePresence {
    Box::new(move || {
        agent
            .hold_tools_connection(run)
            .map(|connection| Box::new(connection) as mcp::PresenceLease)
    })
}

impl ActorServices for RelayServices {
    fn established_actor(&self) -> Option<&ActorIdentity> {
        self.evidence.actor.get().map(|actor| &actor.identity)
    }

    fn authenticate<'a>(
        &'a self,
        credential: Option<&'a str>,
        meta: Option<&'a Value>,
        app: Option<&'a str>,
    ) -> ActorFuture<'a, Result<AuthenticatedActor, ErrorBody>> {
        let Self { access, evidence } = self;
        Box::pin(async move {
            let _authenticating = evidence.authenticating.lock().await;
            let acquire = match access.relay_run(evidence, credential, meta).await? {
                RelayRole::Managed(ManagedRun {
                    current,
                    generation,
                }) => Some(prepare_tool_presence(current.handle, generation)),
                RelayRole::AwaitingSession => return Err(native_session_mismatch()),
                RelayRole::MissingNativeBinding => return Err(native_reconnect_required()),
                RelayRole::UnknownCredential => return Err(unknown_credential(evidence)),
                RelayRole::Guest => {
                    if evidence.actor.get().is_none() {
                        let join = evidence.guest_join(app);
                        let id = access
                            .control
                            .join_guest(join, &evidence.disconnected)
                            .await?
                            .ok_or_else(native_reconnect_required)?;
                        evidence.actor.set(BoundActor::guest(access, id)).ok();
                    }
                    let actor = evidence.bound_actor()?;
                    actor.current(access, &evidence.process)?;
                    None
                }
            };
            let identity = evidence.bound_actor()?.identity.clone();
            Ok(AuthenticatedActor { identity, acquire })
        })
    }

    fn verify_run<'a>(
        &'a self,
        credential: Option<&'a str>,
        meta: Option<&'a Value>,
        event: RelayEvent,
    ) -> ActorFuture<'a, Result<VerifiedRun, ErrorBody>> {
        let Self { access, evidence } = self;
        Box::pin(async move {
            let role = {
                let _authenticating = evidence.authenticating.lock().await;
                access.relay_run(evidence, credential, meta).await?
            };
            let RelayRole::Managed(ManagedRun {
                current: CurrentActor { mut handle, info },
                generation,
            }) = role
            else {
                return Ok(VerifiedRun::default());
            };
            let cli = crate::records::cli_if_valid(handle.rule());
            let initialized = event == RelayEvent::Initialized;
            let instructions = if !initialized {
                None
            } else if cli.is_some_and(Cli::instructs_by_hook) {
                // MCP-2, START-5: The run's own channel supplies its instructions.
                Some(String::new())
            } else {
                let instructions =
                    blocking_in_place(|| access.control.instructions_for_current_run(&info))?;
                let actor = evidence.bound_actor()?;
                handle = actor.current(access, &evidence.process)?.handle;
                Some(instructions)
            };
            // START-46. For a CLI that defers requesting the tool list, the tools count as
            // available when the relay answers `initialize`.
            let ready = !initialized || cli.is_some_and(Cli::defers_tool_list);
            Ok(VerifiedRun {
                instructions,
                acquire: ready.then(|| prepare_tool_presence(handle, generation)),
            })
        })
    }

    fn call(
        &self,
        call: wire::DaemonCall,
        control: SendControl,
        cancel: Cancel,
        stop_accepted: Option<StopNotice>,
    ) -> ActorFuture<'_, Result<CallResult, api_v1::ErrorBody>> {
        let Self { access, evidence } = self;
        Box::pin(async move {
            call.authorize(wire::ClientKind::Mcp)?;
            if let Some(error) = access.records.lifecycle().draining() {
                return Err(error);
            }
            let actor = evidence.bound_actor().map_err(project_error)?;
            let CurrentActor { handle, info } = actor
                .current(access, &evidence.process)
                .map_err(project_error)?;
            let caller = agent_caller(&info);
            drop(info);
            let calling = access.call_with_result(
                &caller,
                call,
                WhenFull::Refuse,
                cancel,
                control,
                stop_accepted,
            );
            let Some((run, _)) = actor.run else {
                return calling.await;
            };
            let Some(tools) = handle.hold_tools_connection(run) else {
                return calling.await;
            };
            tokio::pin!(calling);
            tokio::select! {
                result = &mut calling => result,
                () = handle.wait_for_exit(run) => {
                    drop(tools);
                    calling.await
                }
            }
        })
    }

    fn read_inbox(
        &self,
        read: InboxRead,
        cancel: Cancel,
        output: Option<InboxOutput>,
    ) -> ActorFuture<'_, Result<InboxAnswer, ErrorBody>> {
        let reading = self
            .access
            .read_relay_inbox(&self.evidence, read, cancel, output);
        Box::pin(reading)
    }

    fn discover_clis<'a>(
        &'a self,
        machines: &'a [wire::MachineQuery],
        deadline: Instant,
    ) -> ActorFuture<'a, BTreeMap<String, Result<Vec<String>, String>>> {
        let Self { access, evidence } = self;
        Box::pin(async move {
            let current = evidence
                .bound_actor()
                .and_then(|actor| actor.current(access, &evidence.process));
            match current {
                Ok(current) => {
                    access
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
    }
}

impl RelayLines for RelayConnection {
    fn take(&self, line: &[u8], arrived: Instant, outbox: &Outbox) -> Option<RelayResponse> {
        self.relay
            .take(line, arrived, outbox.clone(), self.link.clone())
    }

    fn settle_cancelled(&self) -> ActorFuture<'_, ()> {
        Box::pin(self.relay.settle_cancelled())
    }

    fn ended(&self, closing_answered: bool) {
        self.relay.close_presence();
        if !closing_answered {
            let RelayServices { access, evidence } = &*self.services;
            evidence.disconnected.store(true, Ordering::Relaxed);
            access.control.end_relay_guest(&evidence.process);
            mark_for_test("relay-disconnected");
        }
    }
}

fn native_session_mismatch() -> ErrorBody {
    ErrorBody::refused("This request does not match the relay's managed session")
}

fn native_reconnect_required() -> ErrorBody {
    // Recovery guidance for a lost native binding (MCP-6, SEC-25).
    ErrorBody::refused(
        "request refused because Facade Framework no longer recognizes this MCP connection. Reload \
         the Facade Framework MCP server in your CLI. Or run 'facade stop AGENT' and then \
         'facade resume -d AGENT'",
    )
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

fn relay_process(peer_pid: Option<u32>) -> Result<ProcessIdentity, ErrorBody> {
    let unread = || ErrorBody::invalid_argument("The relay's process cannot be read");
    let pid = peer_pid.ok_or_else(unread)?;
    let birth = blocking_in_place(|| process::birth(pid))
        .ok()
        .flatten()
        .ok_or_else(unread)?;
    Ok(ProcessIdentity { pid, birth })
}
