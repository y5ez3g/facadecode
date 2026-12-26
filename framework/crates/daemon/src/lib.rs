//! Manages agents and serves clients in one Facade home. A client starts the daemon; the daemon
//! starts the keeper for its first run. Each service keeps a copy of every terminal, so either can
//! replace the other after it ends. The daemon recovers readable agent records, exits, checkpoints
//! and screen logs before it accepts clients (`recovery.rs`), and exits after 30 idle seconds
//! (`lifecycle/`).
//!
//! Its parts each own their data and are joined here, never to each other:
//!
//! - `agent`: each agent's actor, terminal, screen, state, typist, viewers and readiness;
//! - `messages`: messages being delivered, and their numbers;
//! - `runs`: the keeper link, the runs it holds, and how a run is prepared;
//! - `records`: agent numbers, names and reach;
//! - `windows`: working locations;
//! - `guests`: sessions people start that join, MCP members, and integrations;
//! - `lifecycle`: work under way, idle exit, takeover and the daemon log;
//! - `network`: SSH sessions, machine routes and forwarding;
//! - `server`: client connections; `mcp`: Facade Framework's MCP tools behind each relay.
//!
//! This level keeps the list of agents, the store and every write across its tables, and the
//! order in which the parts are called (`operations.rs`, `delivery.rs`, `presence.rs`,
//! `topics.rs`, `relays.rs`, `service.rs`, `recovery.rs`).

#![expect(
    clippy::result_large_err,
    reason = "The API v1 boundaries use the shared structured wire error by value."
)]

mod agent;
mod guests;
mod lifecycle;
mod mcp;
mod messages;
mod network;
mod records;
mod runs;
mod server;
mod windows;

mod api;
mod catalog;
mod command_line;
mod command_replies;
mod delivery;
mod machine_service;
mod network_operations;
mod operations;
mod presence;
mod recovery;
mod relays;
mod remote_agents;
mod result_waits;
mod resume;
mod service;
mod startup_slots;
mod stops;
mod store;
#[cfg(test)]
mod testing;
mod topics;
mod waits;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use facade_base::api_v1::{ApiVersion, daemon as wire};
use facade_base::model::agent::AgentsUpdate;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::machine::new_boot_id;
use facade_base::process::ProcessState;
use facade_base::programs::Held;
use facade_base::service::{self as base_service, Locked, StartupChannel};
use facade_base::startup::DaemonProgress;
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use agent::{AgentCommand, AgentHandle, Screens};
use guests::Guests;
use lifecycle::{Lifecycle, LifecycleActivity, Work};
use messages::Messages;
use network::Network;
use operations::{SessionKey, StartAnswer};
use records::Records;
use resume::SessionNameRead;
use runs::{FoundKeeper, RunEvent, Runs};
use store::Store;
use windows::Windows;

#[doc(hidden)]
pub use store::SCHEMA_VERSION as STORE_SCHEMA_VERSION;

#[cfg(test)]
pub(crate) use testing::test_folder;

/// The queued agent changes allowed before a client must get a complete list instead.
const MAX_QUEUED_AGENT_CHANGES: usize = 1024;
/// How often a running daemon deletes old messages, guests not heard from, and result files no one
/// can use.
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// How long a request ID answers again.
const REQUEST_HOUR: Duration = Duration::from_secs(60 * 60);

/// Default time to deliver a message after the daemon saves it (MSG-18). MCP has the same time to
/// accept a send after the call arrives. Starting a paste can extend the delivery deadline (MSG-55).
const DELIVERY_TIME: Duration = SEND_TIMEOUT.saturating_sub(ANSWER_GRACE);
/// The budget to accept a send into the recipient's inbox.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
/// Time kept for the daemon's delivery receipt to reach the relay.
const ANSWER_GRACE: Duration = Duration::from_millis(500);
const MAX_TERMINAL_SEND: Duration = Duration::from_secs(300);

/// The time an hour before now, as request IDs look back to.
fn an_hour_ago() -> String {
    facade_base::time::iso_time(
        SystemTime::now()
            .checked_sub(REQUEST_HOUR)
            .unwrap_or(SystemTime::UNIX_EPOCH),
    )
}

/// The origin sets a route before the receiver dates its receipt. Keep the route for the
/// one-hour receipt window plus the maximum time a send can spend getting there.
fn send_route_cutoff() -> String {
    let age = REQUEST_HOUR.saturating_add(delivery_ceiling());
    facade_base::time::iso_time(
        SystemTime::now()
            .checked_sub(age)
            .unwrap_or(SystemTime::UNIX_EPOCH),
    )
}

/// The largest persisted delivery window this daemon can admit.
pub(crate) fn delivery_ceiling() -> Duration {
    delivery_limit().max(MAX_TERMINAL_SEND)
}

/// The default delivery time, [`DELIVERY_TIME`]. A debug build reads a longer one from
/// `FACADE_TEST_DELIVERY_MS`, once.
fn delivery_limit() -> Duration {
    static LIMIT: OnceLock<Duration> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        #[cfg(debug_assertions)]
        if let Some(ms) = std::env::var("FACADE_TEST_DELIVERY_MS")
            .ok()
            .and_then(|ms| ms.parse::<u64>().ok())
        {
            return Duration::from_millis(ms);
        }
        DELIVERY_TIME
    })
}

/// The number of agent ID `id`, such as 3 for `a3`, to sort by; the largest for anything else.
fn agent_number(id: &str) -> u64 {
    let digits = id.strip_prefix('a').unwrap_or("");
    digits.parse().unwrap_or(u64::MAX)
}

/// The person, as a message's sender or recipient names it.
pub(crate) const HUMAN: &str = "human";

/// A request is scoped to its caller and the machine holding the start.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct StartKey {
    pub(crate) machine_id: String,
    pub(crate) agent_id: Option<String>,
    pub(crate) window_id: Option<String>,
    pub(crate) request_id: String,
}

/// The SSH destination and optional Facade home saved for a machine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SavedConnection {
    pub(crate) machine_id: String,
    pub(crate) ssh_destination: String,
    pub(crate) remote_home: Option<String>,
}

/// A saved SSH connection and its normalized login arguments.
pub(crate) struct SavedSsh {
    pub(crate) config: SavedConnection,
    pub(crate) argv: Vec<String>,
    pub(crate) reader: Option<SavedReader>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SavedReader {
    UnixCommand,
    UnixShell,
    WindowsShell,
}

/// Who said something to an agent: an agent, by ID and its name then, or the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sender {
    /// An agent ID, or [`HUMAN`].
    pub(crate) from: String,
    pub(crate) from_name: Option<String>,
}

impl Sender {
    pub(crate) fn person() -> Sender {
        Sender {
            from: HUMAN.into(),
            from_name: None,
        }
    }
}

/// How a run's CLI was given Facade Framework's tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToolsGiven {
    /// Not given: the CLI has no rule, or its rule gives none.
    #[default]
    NotInjected,
    /// Given: the CLI starts Facade Framework's MCP server.
    Injected,
    /// Its rule gives them, but Facade Framework could not; the log says why.
    NotGiven,
}

pub(crate) fn effect_deadline_passed() -> ErrorBody {
    ErrorBody::new(
        Reason::OperationTimeout,
        "The request deadline passed before execution",
    )
}

/// Time left to begin the effect itself. Request-key receipt lookups may outlive this budget.
pub(crate) fn effect_time_left(deadline: Option<Instant>) -> Result<Option<Duration>, ErrorBody> {
    deadline
        .map(|deadline| {
            deadline
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())
                .ok_or_else(effect_deadline_passed)
        })
        .transpose()
}

/// A call's cancellation, which its client's `cancel` asks for. A closed connection asks for none.
#[derive(Clone, Default)]
pub(crate) struct Cancel(Option<watch::Receiver<bool>>);

impl Cancel {
    /// The cancellation `cancel` asks for once it turns true.
    pub(crate) fn of(cancel: watch::Receiver<bool>) -> Cancel {
        Cancel(Some(cancel))
    }

    pub(crate) fn is_requested(&self) -> bool {
        self.0.as_ref().is_some_and(|cancel| *cancel.borrow())
    }

    /// Waits until the call is cancelled: never where it cannot be.
    pub(crate) async fn requested(&mut self) {
        if let Some(cancel) = self.0.as_mut()
            && cancel.wait_for(|cancelled| *cancelled).await.is_ok()
        {
            return;
        }
        std::future::pending().await
    }
}

fn log(level: &str, message: &str) {
    facade_base::log::write("daemon", level, message);
}

/// A test barrier: holds here while a test asks, in debug builds only. On a worker of the
/// multi-thread runtime its other tasks move to another thread first.
pub(crate) fn gate_for_test(point: &str) {
    #[cfg(debug_assertions)]
    if std::env::var("FACADE_TEST_GATES")
        .is_ok_and(|gates| gates.split(',').any(|gate| gate == point))
        && tokio::runtime::Handle::try_current().is_ok_and(|handle| {
            handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread
        })
    {
        tokio::task::block_in_place(|| base_service::gate_for_test(point));
        return;
    }
    base_service::gate_for_test(point);
}

/// A test pause, in debug builds only.
pub(crate) fn pause_for_test(point: &str) {
    base_service::pause_for_test(point);
}

/// Runs blocking work, such as a store write, on this thread; on a worker of the multi-thread
/// runtime, the worker's other tasks move to another thread first.
pub(crate) fn blocking_in_place<T>(work: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(work)
        }
        _ => work(),
    }
}

/// Runs blocking work on a blocking worker; a failure is an internal error.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, ErrorBody> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(ErrorBody::internal)?
        .map_err(ErrorBody::internal)
}

/// The daemon: its parts, the agent list and the store that joins them.
pub(crate) struct Daemon {
    /// Lock order: this lock first, then at most one lock of a part, through its methods; the
    /// parts' locks never nest, and the keeper link's and each actor's record are leaf locks.
    agents: Mutex<HashMap<String, AgentHandle>>,
    store: Arc<Store>,
    machine_id: String,
    network: Network,
    machine_changes: tokio::sync::Mutex<()>,
    machine_views: broadcast::Sender<()>,
    remote_agents: Mutex<remote_agents::RemoteAgents>,
    remote_changes: broadcast::Sender<facade_base::api_v1::daemon::AgentsChange>,
    /// Changes for clients following the `agents` topic.
    changes: broadcast::Sender<AgentsUpdate>,
    lifecycle: Arc<Lifecycle>,
    /// The starts under way with a request ID: a second call with the same ID waits for the
    /// first one's answer.
    starting: Mutex<HashMap<StartKey, watch::Receiver<StartAnswer>>>,
    startup_slots: Arc<startup_slots::StartupSlots>,
    stops: stops::StopQueue,
    claimed_sessions: Mutex<HashMap<SessionKey, String>>,
    screens: Screens,
    messages: Arc<Messages>,
    send_store: tokio::sync::Mutex<()>,
    command_replies: command_replies::CommandReplies,
    result_waits: result_waits::ResultWaits,
    runs: Runs,
    records: Records,
    windows: Windows,
    guests: Guests,
    relay_bindings: relays::Bindings,
    #[cfg(unix)]
    login_inventory: command_line::LoginInventory,
    /// `framework/results/`, MCP results too long to return inline.
    results: PathBuf,
    /// What each open watch lets go of when it ends, by its viewer number.
    watch_ends: Mutex<HashMap<u64, topics::ViewerBinding>>,
    /// Why this daemon runs on Windows in a login without a desktop, read as it starts; each start
    /// and resume result carries it (START-65).
    outside_desktop: Option<wire::OutsideDesktop>,
    /// Set as the daemon starts to serve.
    other_machine: std::sync::OnceLock<Arc<dyn OtherMachine>>,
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
            .any(|agent| agent.is_guest() || agent.exit().borrow().is_none())
    }

    fn runs_busy(&self) -> Option<String> {
        self.runs.busy()
    }

    fn guest_listed(&self) -> bool {
        self.guests.any_guest()
    }

    fn screen_writes(&self) -> usize {
        agent::screen_writes()
    }

    fn stop_optional_checkpoints(&self) {
        agent::stop_optional_checkpoints();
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
                    facade_base::address::selector::format_agent_address(
                        &reference.agent_id,
                        &reference.machine_id,
                    )
                });
                let label = service::agent_label_of(info, address, agent.rule().is_some());
                Some(wire::AgentLabel {
                    reference: api::wire_ref(&label.reference),
                    address: label.address,
                    kind: wire::AgentKind::Managed,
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
        self.runs.keeper_api_version()
    }

    fn keeper_build(&self) -> Option<String> {
        self.runs.keeper_info().map(|keeper| keeper.build)
    }

    async fn settle_pastes(&self) -> Vec<oneshot::Receiver<()>> {
        let mut pastes = Vec::new();
        for agent in self.agents() {
            let (reply, settled) = oneshot::channel();
            if agent.send(AgentCommand::SettlePaste { reply }).await {
                pastes.push(settled);
            }
        }
        pastes
    }

    async fn quiet_agents(&self, deadline: tokio::time::Instant) -> bool {
        let mut all_quiet = true;
        for agent in self.agents() {
            let (reply, quiet) = oneshot::channel();
            let quieted = agent.send(AgentCommand::Quiesce { reply }).await
                && matches!(tokio::time::timeout_at(deadline, quiet).await, Ok(Ok(())));
            all_quiet &= quieted || agent.exit().borrow().is_some();
        }
        all_quiet
    }
}

/// A machine that a lookup by name or number alone did not search, as its query left it.
pub struct Unsearched<'a> {
    pub name: &'a str,
    /// It was sleeping and left asleep; otherwise it could not be reached.
    pub sleeping: bool,
    /// Why its query failed, where known.
    pub error: Option<&'a str>,
}

/// What a lookup of `input` alone says about the machines it did not search, if any: the sleeping
/// ones it left asleep and the ones it could not reach, each with its reason. The daemon's
/// not-found error and the Shell's both say it, so a person and a model read the same words.
pub fn unsearched_machines(input: &str, machines: &[Unsearched<'_>]) -> Option<String> {
    let sleeping: Vec<_> = machines
        .iter()
        .filter(|machine| machine.sleeping)
        .map(|machine| machine.name)
        .collect();
    let mut parts = Vec::new();
    let skipped = match sleeping[..] {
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
    if let Some(skipped) = skipped {
        parts.push(format!(
            "{skipped}, or run 'facade resume' to list resumable agents and sessions there"
        ));
    }
    for machine in machines.iter().filter(|machine| !machine.sleeping) {
        let reason = machine.error.unwrap_or("it could not be reached");
        let reason = reason.trim_end_matches('.');
        parts.push(format!("{} could not be searched: {reason}", machine.name));
    }
    (!parts.is_empty()).then(|| parts.join(". "))
}

/// Reads the committed name of the local machine while its daemon is sleeping.
pub fn offline_machine_name() -> Option<String> {
    Store::offline_machine_name(&facade_base::paths::framework_dir().ok()?)
}

/// The current committed process for a shared session hook. Reads existing store fields only;
/// a missing, ended or unreadable run supplies no identity and starts no service (LIFE-48).
pub fn session_hook_run(agent: &str, rule: &str) -> Option<facade_base::process::ProcessIdentity> {
    Store::session_hook_run(&facade_base::paths::framework_dir().ok()?, agent, rule)
}

/// The other machine's side of a `machine.remove` with a scope, asked over the saved connection
/// (SEC-36, SEC-37). The program that runs the daemon provides it; the daemon owns the order.
pub trait OtherMachine: Send + Sync {
    /// Asks `machine_id` to remove the key lines marked with `local_id` and, with the
    /// `bidirectional` scope, the connection it saved back. It blocks until SSH ends.
    fn remove(
        &self,
        saved: &wire::SshTransport,
        machine_id: &str,
        local_id: &str,
        scope: wire::RemovalScope,
    ) -> wire::RemovalThere;
}

/// Runs the daemon: `facade daemon`. The keeper starts it in the background; it can also run in
/// the foreground.
pub fn run(other_machine: Arc<dyn OtherMachine>) -> anyhow::Result<()> {
    let mut channel = StartupChannel::take();
    base_service::close_inherited(channel.as_ref(), None)
        .map_err(|err| failed(&mut channel, err.into()))?;
    facade_base::perf::start("daemon");
    facade_base::limits::raise_open_files();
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
        start_and_serve(&mut channel, &mut progress, other_machine)
            .await
            .map_err(|err| {
                if let (Some(progress), Ok(framework)) =
                    (progress, facade_base::paths::framework_dir())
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

#[cfg(feature = "perf")]
fn perf_number<T: std::str::FromStr>(name: &str) -> anyhow::Result<Option<T>> {
    match std::env::var(name) {
        Ok(value) => value
            .parse()
            .map(Some)
            .map_err(|_| anyhow::anyhow!("{name} has an invalid numeric value")),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(err) => Err(anyhow::anyhow!("could not read {name}: {err}")),
    }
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
    other_machine: Arc<dyn OtherMachine>,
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
    lifecycle::take_clean_end(&framework);
    let program = facade_base::programs::install_running()?;
    let held = Arc::new(Held::open(&program, &facade_base::build_id())?);
    let (run_events, run_events_rx) = mpsc::unbounded_channel::<RunEvent>();
    let runs = Runs::new(&framework, held.clone(), run_events);
    startup.advance("connecting to the keeper")?;
    let held_agents = match runs.find_keeper_at_startup(startup).await? {
        FoundKeeper::Connected { build, held } => {
            // The launchers every run names point at this build once the keeper is found; the
            // folder of the build it runs from stays.
            facade_base::programs::point_launchers_at(&facade_base::build_id(), &[build])?;
            held
        }
        FoundKeeper::Absent => {
            facade_base::programs::point_launchers_at(&facade_base::build_id(), &[])?;
            Vec::new()
        }
    };
    facade_base::perf_mark!("c6.daemon.keeper_found", "");
    startup.advance("opening the store")?;
    let progress = recovery::RecoveryProgress::start();
    let opened = {
        let framework = framework.clone();
        let ids: Vec<String> = held_agents
            .iter()
            .map(|agent| agent.agent_id.clone())
            .collect();
        tokio::task::spawn_blocking(move || Store::open(&framework, &ids)).await??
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
    let home = framework
        .parent()
        .expect("framework is inside the Facade home");
    let control_dir = facade_base::ssh::ssh_control_dir(home)?;
    let network = Network::new(
        wire::ConnectedMachine {
            machine_id: opened.machine_id.clone(),
            boot_id: new_boot_id(),
            name: opened.machine_name,
            build: facade_base::build_id(),
            ssh_cleans_processes: facade_base::system::ssh_cleans_processes(Duration::from_secs(1))
                .await,
        },
        control_dir,
        network_events,
    );
    let daemon = Arc::new(Daemon::new(
        &framework,
        store,
        opened.machine_id,
        network,
        runs,
    ));
    let _ = daemon.other_machine.set(other_machine);
    if daemon.outside_desktop == Some(wire::OutsideDesktop::TaskFailed)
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
    let recovered_exits = {
        let recovering = daemon.recover(held_agents, opened.records, &opened.agent_ids, &progress);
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
    for (exit, agent) in recovered_exits {
        daemon.settle_exit(agent.id().to_string(), exit, agent);
    }
    daemon.expire_agents(&kept_since(SystemTime::now())).await;
    // What an earlier version placed, or a project entry, whose runs ended while no daemon ran goes now.
    daemon.runs.release_unused_project_files();
    daemon.runs.serve_keeper();
    if let Some(results) = daemon.messages.take_results() {
        tokio::spawn(delivery::deliver_results(daemon.clone(), results));
    }
    tokio::spawn(follow_runs(daemon.clone(), run_events_rx));
    tokio::spawn(follow_session_names(
        daemon.clone(),
        daemon.changes.subscribe(),
    ));
    tokio::spawn(sweep_every_hour(daemon.clone()));
    // Clients are accepted only after recovery, so that they see every readable agent.
    let listener = server::bind()?;
    facade_base::perf_mark!("c6.daemon.listening", "");
    let lifecycle = daemon.lifecycle.clone();
    daemon.network.set_session_work(move |work| {
        let work = match work {
            network::SessionWork::Call => Work::Call,
            network::SessionWork::Open
            | network::SessionWork::Viewer
            | network::SessionWork::Foreground => Work::MachineSession,
        };
        lifecycle
            .begin(work)
            .map(|guard| Box::new(guard) as network::SessionHold)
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
    tokio::spawn(machine_service::follow_network(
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
    server::serve(listener, daemon, closed, paused, || {
        facade_base::perf_mark!("c6.daemon.accepting", "");
        startup.ready()?;
        if let Some(channel) = channel.take() {
            channel.started();
        }
        Ok(())
    })
    .await
}

/// Handles what runs report, as it comes: a run's first exit, and a session its CLI reported,
/// committed before the agent is told.
async fn follow_runs(daemon: Arc<Daemon>, mut events: mpsc::UnboundedReceiver<RunEvent>) {
    while let Some(event) = events.recv().await {
        match event {
            RunEvent::StopAccepted(stop) => {
                if let Some(process) = &stop.save_creator_stop
                    && let Err(error) =
                        blocking_in_place(|| daemon.store.record_creator_stop(&stop.id, process))
                {
                    log("warn", &format!("{error:#}"));
                }
                daemon.runs.confirm_stop(stop);
            }
            RunEvent::Exited { id, exit } => daemon.record_exit(&id, exit),
            RunEvent::Session {
                id,
                run,
                session,
                committed,
            } => {
                let daemon = daemon.clone();
                tokio::spawn(async move {
                    let saved = daemon.record_session(&id, run, session.clone()).await;
                    let _ = committed.send(saved);
                    if saved
                        && let Some(session) = session
                        && let Some(agent) =
                            daemon.get_agent(&id).filter(|agent| agent.run() == run)
                    {
                        daemon
                            .learn_session_name(&agent, SessionNameRead::Captured(session))
                            .await;
                    }
                });
            }
            RunEvent::SessionConfirmed { id, run } => {
                if let Some(agent) = daemon.get_agent(&id).filter(|agent| agent.run() == run) {
                    let daemon = daemon.clone();
                    tokio::spawn(async move {
                        daemon
                            .learn_session_name(&agent, SessionNameRead::Refresh)
                            .await;
                    });
                }
            }
        }
    }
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
    fn new(
        framework: &Path,
        store: Arc<Store>,
        machine_id: String,
        network: Network,
        runs: Runs,
    ) -> Self {
        Self {
            agents: Mutex::default(),
            changes: broadcast::channel(MAX_QUEUED_AGENT_CHANGES).0,
            lifecycle: Lifecycle::new(),
            starting: Mutex::default(),
            startup_slots: startup_slots::StartupSlots::for_machine(),
            stops: stops::StopQueue::new(),
            claimed_sessions: Mutex::default(),
            screens: Screens::new(framework.join("screens")),
            windows: Windows::default(),
            guests: Guests::new(store.guest_table()),
            relay_bindings: relays::Bindings::new(store.native_relay_table()),
            #[cfg(unix)]
            login_inventory: command_line::LoginInventory::default(),
            results: mcp::results_folder(framework),
            watch_ends: Mutex::default(),
            outside_desktop: facade_base::programs::outside_desktop(framework),
            other_machine: std::sync::OnceLock::new(),
            messages: Arc::new(Messages::new(store.message_table(), machine_id.clone())),
            send_store: tokio::sync::Mutex::default(),
            command_replies: command_replies::CommandReplies::default(),
            result_waits: result_waits::ResultWaits::default(),
            runs,
            records: Records::new(store.number_table()),
            machine_id,
            network,
            machine_changes: tokio::sync::Mutex::new(()),
            machine_views: broadcast::channel(MAX_QUEUED_AGENT_CHANGES).0,
            remote_agents: Mutex::default(),
            remote_changes: broadcast::channel(MAX_QUEUED_AGENT_CHANGES).0,
            store,
        }
    }

    /// Commits the session run `run` of agent `id` reported, then tells the agent. False where
    /// the commit failed: the next read tries again.
    async fn record_session(&self, id: &str, run: u64, session: Option<String>) -> bool {
        let Some(agent) = self.get_agent(id).filter(|agent| agent.run() == run) else {
            return true;
        };
        gate_for_test("before-session-commit");
        let (store, saved, saving) = (self.store.clone(), id.to_string(), session.clone());
        if let Err(error) = blocking(move || store.record_session(&saved, saving.as_deref())).await
        {
            log(
                "warn",
                &format!("could not save the session of {id}: {}", error.message),
            );
            return false;
        }
        agent
            .send(agent::AgentCommand::RecordSession(session))
            .await;
        true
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
        mcp::clean_results(&self.results, now, &|number| self.messages.keeps(number));
        self.relay_bindings.sweep();
        if let Err(err) = lifecycle::prune(now) {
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
        let before = kept_since(now);
        daemon.end_unheard_guests(&before);
        daemon.expire_agents(&before).await;
        let sweeping = daemon.clone();
        let _ = tokio::task::spawn_blocking(move || sweeping.sweep(now)).await;
    }
}

fn kept_since(now: SystemTime) -> String {
    facade_base::time::iso_time(
        now.checked_sub(messages::KEPT_FOR)
            .unwrap_or(SystemTime::UNIX_EPOCH),
    )
}
