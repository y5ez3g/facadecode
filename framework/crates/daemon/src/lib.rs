//! Manages agents and serves clients in one Facade home. A client starts the daemon; the daemon
//! starts the keeper for its first run. Each service keeps a copy of every terminal, so either can
//! replace the other after it ends. The daemon recovers readable agent records, exits, checkpoints
//! and screen logs before it accepts clients (`control/runs.rs`), and exits after 30 idle seconds
//! (`lifecycle/`).
//!
//! Its parts each own their data and are joined here, never to each other:
//!
//! - `messages`: messages being delivered, and their numbers;
//! - `records`: agent numbers, names and reach;
//! - `windows`: working locations;
//! - `guests`: sessions people start that join, MCP members, and integrations;
//! - `lifecycle`: work under way, idle exit, takeover and the daemon log;
//! - `network`: SSH sessions, machine routes and forwarding;
//! - `server`: client connections; `mcp`: Facade Framework's MCP tools behind each relay.
//!
//! The kernel's `runtime` runs the CLIs. `records/agents.rs` joins what it says of a run to the agent's
//! record, and saves what the run reports.
//!
//! This level keeps the list of agents, the store and every write across its tables, and the
//! order in which the parts are called (`records/agents.rs`, `control/start.rs`, `control/stop.rs`, `control/runs.rs`,
//! `bus/delivery/mod.rs`, `bus/notices.rs`, `control/guests/presence.rs`, `access/topics.rs`, `access/relays/mod.rs`, `access/calls.rs`).

#![expect(
    clippy::result_large_err,
    reason = "The API v1 boundaries use the shared structured wire error by value."
)]

mod access;
mod bus;
mod control;
mod network;
mod records;
#[cfg(test)]
mod test_support;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use facade_base::api_v1::{ApiVersion, daemon as wire};
use facade_base::model::agent::AgentsUpdate;
use facade_base::model::{agent::AgentKind, machine::OutsideDesktop};
use facade_base::process::ProcessState;
use facade_base::service::{self as base_service, Locked, StartupChannel};
use facade_base::startup::DaemonProgress;
use facade_base::system::random_uuid;
use facade_base::task::blocking_in_place;
use facade_base::test_points::{gate_for_test, pause_for_test};
use facade_kernel::runtime::{BegunPastes, Busy, Connected, Recovery, Runtime};
use tokio::sync::{broadcast, mpsc, watch};

use crate::bus::messages::Messages;
use crate::control::guests::Guests;
use crate::control::locations::Windows;
use crate::control::resume::SessionNameRead;
use crate::control::start::{SessionKey, StartAnswer};
use crate::network::connections::Network;
use crate::network::lookup::Records;
use crate::records::agents::AgentHandle;
use crate::records::lifecycle::{Lifecycle, LifecycleActivity, Work};
use crate::records::store::{StartKey, Store};
use crate::records::{log, time_limits};

pub use crate::records::store::saved;

#[cfg(feature = "test-support")]
pub use crate::records::store::SCHEMA_VERSION as STORE_SCHEMA_VERSION;

/// The queued agent changes allowed before a client must get a complete list instead.
const MAX_QUEUED_AGENT_CHANGES: usize = 1024;
/// How often a running daemon deletes old messages, guests not heard from, and result files no one
/// can use.
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// Removes the daemon socket and, if empty, the SSH control folder, then exits (NET-58).
pub(crate) fn remove_endpoints_and_exit() -> ! {
    if let Ok(socket) = facade_base::paths::daemon_socket() {
        let _ = std::fs::remove_file(socket);
    }
    if let Ok(home) = facade_base::paths::facade_home() {
        facade_base::ssh::remove_ssh_control_dir(&home);
    }
    std::process::exit(0)
}

/// The daemon: its parts, the agent list and the store that joins them.
pub(crate) struct Daemon {
    /// Lock order: this lock first, then at most one lock of a part, through its methods; the
    /// parts' locks never nest. An agent's record comes after both: it is also read while the
    /// account of the messages is held. Under it only the status of the agent's run is read, whose
    /// lock is a leaf, as the keeper link's is.
    agents: Mutex<HashMap<String, AgentHandle>>,
    store: Arc<Store>,
    machine_id: String,
    network: Network,
    machine_changes: tokio::sync::Mutex<()>,
    machine_views: broadcast::Sender<()>,
    remote_agents: Mutex<crate::network::remote_agents::RemoteAgents>,
    remote_changes: broadcast::Sender<facade_base::api_v1::daemon::AgentsChange>,
    /// Changes for clients following the `agents` topic.
    changes: broadcast::Sender<AgentsUpdate>,
    lifecycle: Arc<Lifecycle>,
    /// The starts under way with a request ID: a second call with the same ID waits for the
    /// first one's answer.
    starting: Mutex<HashMap<StartKey, watch::Receiver<StartAnswer>>>,
    startup_slots: Arc<crate::control::startup_slots::StartupSlots>,
    stops: crate::control::stop::StopQueue,
    claimed_sessions: Mutex<HashMap<SessionKey, String>>,
    messages: Arc<Messages>,
    send_store: tokio::sync::Mutex<()>,
    command_replies: crate::bus::command_replies::CommandReplies,
    result_waits: crate::bus::result_waits::ResultWaits,
    runtime: Runtime,
    records: Records,
    windows: Windows,
    guests: Guests,
    relay_bindings: crate::access::relays::Bindings,
    #[cfg(unix)]
    login_inventory: crate::control::launch::LoginInventory,
    /// `framework/results/`, MCP results too long to return inline.
    results: PathBuf,
    /// What each open watch lets go of when it ends, by its viewer number.
    watch_ends: Mutex<HashMap<u64, crate::access::topics::ViewerBinding>>,
    /// Why this daemon runs on Windows in a login without a desktop, read as it starts; each start
    /// and resume result carries it (START-65).
    outside_desktop: Option<OutsideDesktop>,
    remove_over_ssh: RemoveOverSsh,
}

impl LifecycleActivity for Daemon {
    async fn announce_machine_sleeping(&self) {
        self.network.announce_sleeping().await;
    }

    fn holds_agents(&self) -> bool {
        self.agents
            .lock()
            .unwrap()
            .values()
            .any(|agent| agent.is_guest() || agent.exit().is_none())
    }

    fn runs_busy(&self) -> Option<Busy> {
        self.runtime.busy()
    }

    fn guest_listed(&self) -> bool {
        self.guests.any_guest()
    }

    fn writing_screens(&self) -> bool {
        self.runtime.writing_screens()
    }

    async fn close_runs(&self) {
        self.runtime.close().await;
    }

    fn running_managed_agents(&self) -> Vec<wire::AgentLabel> {
        self.agents()
            .into_iter()
            .filter_map(|agent| {
                let info = agent.info();
                if info.guest || info.process != ProcessState::Running {
                    return None;
                }
                let reference = info.reference();
                let address = self.agent_address(&reference).unwrap_or_else(|_| {
                    facade_base::address::format_agent_address(
                        &reference.agent_id,
                        &reference.machine_id,
                    )
                });
                let label =
                    crate::access::calls::agent_label_of(info, address, agent.rule().is_some());
                Some(wire::AgentLabel {
                    reference: crate::records::api::wire_ref(&label.reference),
                    address: label.address,
                    kind: AgentKind::Managed,
                    name: label.name,
                    cli: label.cli,
                    state: label.state,
                    resumable: label.resumable,
                })
            })
            .collect()
    }

    fn running_count(&self) -> usize {
        self.active_count()
    }

    fn keeper_api_version(&self) -> Option<ApiVersion> {
        self.runtime.keeper_api_version()
    }

    fn keeper_build(&self) -> Option<String> {
        self.runtime.keeper().map(|keeper| keeper.build)
    }

    async fn pause_pastes(&self) -> BegunPastes {
        self.runtime.pause_pastes().await
    }

    async fn quiesce_agents(&self, deadline: tokio::time::Instant) -> bool {
        self.runtime.quiesce(deadline).await
    }
}

/// The callback for the remote part of a machine removal. See [`serve`] for its arguments and
/// behavior.
pub(crate) type RemoveOverSsh = fn(
    saved: &wire::SshTransport,
    machine_id: &str,
    local_id: &str,
    scope: wire::RemovalScope,
) -> wire::RemovalThere;

/// Runs the daemon for this Facade home (`facade daemon`). The keeper starts the daemon in the
/// background. The daemon can also run in the foreground. This function returns immediately if
/// another daemon already serves the home.
///
/// For the remote part of `machine.remove`, the daemon calls
/// `remove_over_ssh(saved, machine_id, local_id, scope)` (SEC-36, SEC-37). `machine_id` identifies
/// the remote machine. `local_id` identifies this machine. The callback connects using the SSH
/// settings in `saved` and verifies that the remote machine's ID matches `machine_id`. It then asks
/// that machine to remove the key lines marked with `local_id`. With `Bidirectional` scope, it also
/// asks the remote machine to remove its saved connection to this machine. The call blocks until
/// SSH exits. The daemon decides when to make the request. The program that calls `serve` handles
/// the SSH login.
pub fn serve(remove_over_ssh: RemoveOverSsh) -> anyhow::Result<()> {
    let mut channel = StartupChannel::take();
    base_service::close_inherited(channel.as_ref(), None)
        .map_err(|err| failed(&mut channel, err.into()))?;
    facade_base::perf::start("daemon");
    facade_base::system::raise_open_files();
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    // The daemon owns one runtime sizing policy for all platforms (ARCH-6).
    builder
        .worker_threads(2)
        .thread_name("facade-worker")
        .max_blocking_threads(64)
        .thread_keep_alive(Duration::from_secs(1))
        .enable_all();
    #[cfg(feature = "perf")]
    builder
        .on_thread_start(facade_base::perf::thread_started)
        .on_thread_stop(facade_base::perf::thread_stopped);
    #[cfg(feature = "perf")]
    apply_perf_runtime_overrides(&mut builder).map_err(|err| failed(&mut channel, err))?;
    let runtime = builder
        .build()
        .map_err(|err| failed(&mut channel, err.into()))?;
    runtime.block_on(async {
        let mut progress = None;
        start_and_serve(&mut channel, &mut progress, remove_over_ssh)
            .await
            .map_err(|err| {
                if let (Some(progress), Ok(framework)) =
                    (progress, facade_base::paths::framework_folder())
                {
                    let _ = progress.failed(&framework, &format!("{err:#}"));
                }
                failed(&mut channel, err)
            })
    })
}

#[cfg(feature = "perf")]
fn apply_perf_runtime_overrides(builder: &mut tokio::runtime::Builder) -> anyhow::Result<()> {
    use std::num::NonZeroUsize;

    use crate::records::store::perf_number;

    if let Some(workers) = perf_number::<NonZeroUsize>("FACADE_PERF_WORKERS")? {
        builder.worker_threads(workers.get());
    }
    if let Some(max) = perf_number::<NonZeroUsize>("FACADE_PERF_BLOCKING_MAX")? {
        builder.max_blocking_threads(max.get());
    }
    if let Some(ms) = perf_number("FACADE_PERF_BLOCKING_KEEPALIVE_MS")? {
        builder.thread_keep_alive(Duration::from_millis(ms));
    }
    Ok(())
}

/// Reports a failed start on the startup channel, which the starting command prints.
fn failed(channel: &mut Option<StartupChannel>, err: anyhow::Error) -> anyhow::Error {
    if let Some(channel) = channel.take() {
        channel.failed(&format!("{err:#}"));
    }
    err
}

async fn start_and_serve(
    channel: &mut Option<StartupChannel>,
    startup: &mut Option<DaemonProgress>,
    remove_over_ssh: RemoveOverSsh,
) -> anyhow::Result<()> {
    let framework = base_service::create_private_home()?;
    // The lock comes before the store, the keeper and the socket: a daemon that does not get it
    // changes nothing.
    match base_service::lock_home(&framework, base_service::Service::Daemon)? {
        Locked::Held => {
            pause_for_test("after-daemon-lock");
            *startup = Some(DaemonProgress::start(&framework)?);
            gate_for_test("after-daemon-lock");
            #[cfg(debug_assertions)]
            if framework.join("die-after-lock").exists() {
                use std::io::Write;
                let mut launches = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(framework.join("test-launches"))?;
                writeln!(launches, "{}", std::process::id())?;
                std::process::exit(1);
            }
        }
        Locked::Contended => {
            log("info", "another daemon holds the daemon lock; exiting");
            if let Some(channel) = channel.take() {
                channel.contention();
            }
            return Ok(());
        }
    }
    facade_base::perf_mark!("c6.daemon.locked", "");
    let startup = startup.as_ref().expect("the daemon holds its lock");
    crate::records::lifecycle::take_clean_end(&framework);
    let held = Arc::new(facade_base::install::install_this_build()?);
    startup.advance("connecting to the keeper")?;
    // As written: the keeper's socket is named after the home's spelling.
    let home = facade_base::paths::facade_home()?;
    let connected = Runtime::connect(&home, held, startup).await?;
    let (keeper_build, held_runs) = connected
        .keeper()
        .map(|keeper| (vec![keeper.build.clone()], keeper.agents.clone()))
        .unwrap_or_default();
    // The launchers every run names point at this build once the keeper is found; the folder of the
    // build it runs from stays.
    facade_base::install::point_launchers_at(&facade_base::build::id(), &keeper_build)?;
    facade_base::perf_mark!("c6.daemon.keeper_found", "");
    startup.advance("opening the store")?;
    let progress = crate::control::runs::RecoveryProgress::start();
    let opened = {
        let framework = framework.clone();
        tokio::task::spawn_blocking(move || Store::open(&framework, &held_runs)).await??
    };
    facade_base::perf_mark!("c6.daemon.store_open", "");
    progress.advance();
    startup.advance("store opened")?;
    let store = opened.store.clone();
    let readable: std::collections::HashSet<String> = opened
        .records
        .iter()
        .map(|record| record.agent_id.clone())
        .collect();
    let (network_events, network_events_rx) = mpsc::unbounded_channel();
    let network = Network::new(
        wire::ConnectedMachine {
            machine_id: opened.machine_id.clone(),
            boot_id: random_uuid(),
            name: opened.machine_name,
            build: facade_base::build::id(),
            ssh_cleans_processes: facade_base::system::ssh_cleans_processes(Duration::from_secs(1))
                .await,
        },
        Some(home),
        network_events,
    );
    let (daemon, recovery) = Daemon::new(
        &framework,
        store,
        opened.machine_id,
        network,
        connected,
        remove_over_ssh,
    );
    let daemon = Arc::new(daemon);
    if daemon.outside_desktop == Some(OutsideDesktop::TaskFailed)
        && let Some(why) = facade_base::startup::Attempt::inherited(&framework)
            .and_then(|attempt| attempt.desktop_failure())
    {
        let why = why.trim_end_matches('.');
        log(
            "warn",
            &format!("started outside the Windows desktop because {why}"),
        );
    }
    daemon
        .records
        .keep_unreadable(opened.agent_ids.difference(&readable).cloned().collect());
    daemon.sweep(SystemTime::now());
    startup.advance("recovering the home")?;
    gate_for_test("before-recovery");
    let recovered_prompts = opened
        .records
        .iter()
        .filter_map(|record| record.prompt)
        .collect::<HashSet<_>>();
    let (recovered, reports) = {
        let recovering = daemon.recover(recovery, opened.records, &opened.agent_ids, &progress);
        tokio::pin!(recovering);
        let mut count = progress.count();
        let mut updates = tokio::time::interval(Duration::from_millis(250));
        loop {
            tokio::select! {
                result = &mut recovering => break result?,
                _ = updates.tick() => {
                    let advanced = progress.count();
                    if advanced > count {
                        count = advanced;
                        startup.advance(&format!("recovering the home ({count} steps completed)"))?;
                    }
                }
            }
        }
    };
    facade_base::perf_mark!("c6.daemon.recovered", "");
    startup.advance("records recovered")?;
    daemon.restore_guests()?;
    daemon.take_up_messages(&recovered_prompts).await?;
    for back in recovered {
        daemon.follow_run(back.agent, back.events, back.draining);
    }
    daemon
        .expire_agents(&time_limits::kept_since(SystemTime::now()))
        .await;
    reports.serve();
    if let Some(results) = daemon.messages.take_results() {
        tokio::spawn(crate::bus::notices::deliver_results(
            daemon.clone(),
            results,
        ));
    }
    tokio::spawn(follow_session_names(
        daemon.clone(),
        daemon.changes.subscribe(),
    ));
    tokio::spawn(sweep_every_hour(daemon.clone()));
    // LIFE-49. A Facade home can contain thousands of old startup folders. Delete them in the
    // background so clients need not wait.
    tokio::task::spawn_blocking(move || {
        if let Err(error) = facade_base::startup::delete_old_attempts(&framework) {
            log(
                "warn",
                &format!("could not clean up old startup folders: {error}"),
            );
        }
    });
    // Clients are accepted only after recovery, so that they see every readable agent.
    let listener = crate::access::server::bind()?;
    facade_base::perf_mark!("c6.daemon.listening", "");
    let lifecycle = daemon.lifecycle.clone();
    daemon.network.set_session_work(move |work| {
        let work = match work {
            crate::network::connections::SessionWork::Call => Work::Call,
            crate::network::connections::SessionWork::Open
            | crate::network::connections::SessionWork::Viewer
            | crate::network::connections::SessionWork::Foreground => Work::MachineSession,
        };
        lifecycle
            .begin(work)
            .map(|guard| Box::new(guard) as crate::network::connections::SessionHold)
    });
    let weak_daemon = Arc::downgrade(&daemon);
    daemon.network.set_target(move |request| {
        let Some(daemon) = weak_daemon.upgrade() else {
            return false;
        };
        tokio::spawn(async move { daemon.serve_target(request).await });
        true
    });
    // The names machines were last seen with, for errors about one that is not in the live table.
    let store = daemon.store.clone();
    daemon.network.set_machine_names(move |machine_id| {
        blocking_in_place(|| store.known_machine_names())
            .ok()?
            .remove(machine_id)
    });
    daemon.restore_machine_connections()?;
    tokio::spawn(crate::network::machines::follow_network(
        daemon.clone(),
        network_events_rx,
    ));
    let (closing, closed) = watch::channel(false);
    let (paused, observed_paused) = watch::channel(false);
    tokio::spawn(
        daemon
            .lifecycle
            .clone()
            .exit_when_idle(daemon.clone(), closing, observed_paused),
    );
    crate::access::server::serve(listener, daemon, closed, paused, || {
        facade_base::perf_mark!("c6.daemon.accepting", "");
        startup.ready()?;
        if let Some(channel) = channel.take() {
            channel.started();
        }
        Ok(())
    })
    .await
}

/// DAPI-17: Refreshes the name at turn end and fills a missing name on the first submission or
/// on entering Error. The name's own publication does not trigger another read.
async fn follow_session_names(daemon: Arc<Daemon>, mut changes: broadcast::Receiver<AgentsUpdate>) {
    use facade_base::model::agent::ManagedAgentState;

    let mut previous = HashMap::new();
    loop {
        match changes.recv().await {
            Ok(AgentsUpdate::Updated { agent }) if !agent.guest => {
                let submitted = agent.said.is_some();
                let (state, had_submission) = previous
                    .insert(agent.agent_id.clone(), (agent.state, submitted))
                    .unwrap_or((ManagedAgentState::Starting, false));
                let read = if state == ManagedAgentState::Working
                    && matches!(
                        agent.state,
                        ManagedAgentState::Idle | ManagedAgentState::JustDone
                    ) {
                    SessionNameRead::Refresh
                } else if agent.process == ProcessState::Running
                    && ((submitted && !had_submission)
                        || (agent.state == ManagedAgentState::Error && state != agent.state))
                {
                    SessionNameRead::IfMissing
                } else {
                    continue;
                };
                if let Some(agent) = daemon.get_agent(&agent.agent_id) {
                    let daemon = daemon.clone();
                    tokio::spawn(async move { daemon.learn_session_name(&agent, read).await });
                }
            }
            Ok(AgentsUpdate::Removed { agent_id, .. }) => {
                previous.remove(&agent_id);
            }
            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

impl Daemon {
    /// The daemon, and what brings back the agents of the one before.
    fn new(
        framework: &Path,
        store: Arc<Store>,
        machine_id: String,
        network: Network,
        connected: Connected,
        remove_over_ssh: RemoveOverSsh,
    ) -> (Self, Recovery) {
        let messages = Arc::new(Messages::new(store.message_table(), machine_id.clone()));
        let (runtime, recovery) = connected.open(Arc::new(messages.delivery_handle()));
        let daemon = Self {
            agents: Mutex::default(),
            changes: broadcast::channel(MAX_QUEUED_AGENT_CHANGES).0,
            lifecycle: Lifecycle::new(),
            starting: Mutex::default(),
            startup_slots: crate::control::startup_slots::StartupSlots::for_machine(),
            stops: crate::control::stop::StopQueue::new(),
            claimed_sessions: Mutex::default(),
            windows: Windows::default(),
            guests: Guests::new(store.guest_table()),
            relay_bindings: crate::access::relays::Bindings::new(store.native_relay_table()),
            #[cfg(unix)]
            login_inventory: crate::control::launch::LoginInventory::default(),
            results: crate::access::mcp::results_folder(framework),
            watch_ends: Mutex::default(),
            outside_desktop: facade_base::service::outside_desktop(framework),
            remove_over_ssh,
            messages,
            send_store: tokio::sync::Mutex::default(),
            command_replies: crate::bus::command_replies::CommandReplies::default(),
            result_waits: crate::bus::result_waits::ResultWaits::default(),
            runtime,
            records: Records::new(store.number_table()),
            machine_id,
            network,
            machine_changes: tokio::sync::Mutex::new(()),
            machine_views: broadcast::channel(MAX_QUEUED_AGENT_CHANGES).0,
            remote_agents: Mutex::default(),
            remote_changes: broadcast::channel(MAX_QUEUED_AGENT_CHANGES).0,
            store,
        };
        (daemon, recovery)
    }

    /// The hourly cleanup, in this order: guests not heard from for as long as messages are
    /// kept end, messages kept for 30 days go, then the result files no one can use.
    fn sweep(&self, now: SystemTime) {
        match self.messages.expire(now) {
            Ok(0) => {}
            Ok(deleted) => log(
                "info",
                &format!("deleted {deleted} messages kept for 30 days"),
            ),
            Err(err) => log("warn", &format!("{err:#}")),
        }
        crate::access::mcp::clean_results(&self.results, now, &|number| {
            self.messages.keeps(number)
        });
        self.relay_bindings.sweep();
        if let Err(err) = crate::records::lifecycle::prune(now) {
            log(
                "warn",
                &format!("could not prune the daemon's log: {err:#}"),
            );
        }
    }
}

async fn sweep_every_hour(daemon: Arc<Daemon>) {
    let first = tokio::time::Instant::now() + SWEEP_INTERVAL;
    let mut hours = tokio::time::interval_at(first, SWEEP_INTERVAL);
    loop {
        hours.tick().await;
        let now = SystemTime::now();
        let before = time_limits::kept_since(now);
        daemon.end_unheard_guests(&before);
        daemon.expire_agents(&before).await;
        let sweeping = daemon.clone();
        let _ = tokio::task::spawn_blocking(move || sweeping.sweep(now)).await;
    }
}
