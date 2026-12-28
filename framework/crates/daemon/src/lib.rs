//! Manages agents and serves clients in one Facade home. A client starts the daemon; the daemon
//! starts the keeper for its first run. Each service keeps a copy of every terminal, so either can
//! replace the other after it ends. The daemon recovers readable agent records, exits, checkpoints
//! and screen logs before it accepts clients (`control/runs.rs`), and exits after 30 idle seconds
//! (`lifecycle/`).
//!
//! Its parts each own their data and are joined here, never to each other:
//!
//! - `messages` tracks deliveries and message numbers.
//! - `records` manages the store, agent list, agent numbers and names.
//! - `control` starts and stops agents, manages runs and working locations, and tracks Guests.
//! - `lifecycle` tracks work, idle shutdown, handover and the daemon log.
//! - `network` manages SSH sessions, routes and forwarding.
//! - `server` handles client connections. `mcp` serves Facade Framework's MCP tools through each
//!   relay.
//!
//! The kernel's `runtime` runs the CLIs. `records/agents.rs` joins what it says of a run to the agent's
//! record, and `control/runs.rs` saves what the run reports.
//!
//! The following files coordinate operations across modules (`records/agents.rs`,
//! `control/start.rs`, `control/stop.rs`, `control/runs.rs`, `bus/delivery/mod.rs`,
//! `bus/notices.rs`, `control/guests/presence.rs`, `access/topics.rs`, `access/relays/mod.rs`,
//! `access/calls.rs`).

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

use facade_base::api_v1::daemon as wire;
use facade_base::model::machine::OutsideDesktop;
use facade_base::service::{self as base_service, Locked, StartupChannel};
use facade_base::startup::DaemonProgress;
use facade_base::system::random_uuid;
use facade_base::test_points::{gate_for_test, pause_for_test};
use facade_kernel::runtime::{Connected, Recovery, Runtime};
use tokio::sync::{mpsc, watch};

use crate::bus::Bus;
use crate::control::{Control, RecoveryProgress};
use crate::network::{Network, RemoveOverSsh};
use crate::records::{Records, Store, log, time_limits};

pub use crate::records::saved;

#[cfg(feature = "test-support")]
pub use crate::records::SCHEMA_VERSION as STORE_SCHEMA_VERSION;

/// How often a running daemon deletes old messages, guests not heard from, and result files no one
/// can use.
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// The shared state of the daemon and its modules.
pub(crate) struct Daemon {
    records: Arc<Records>,
    network: Arc<Network>,
    bus: Arc<Bus>,
    control: Arc<Control>,
    relay_bindings: crate::access::relays::Bindings,
    /// `framework/results/`, MCP results too long to return inline.
    results: PathBuf,
    /// What each open watch lets go of when it ends, by its viewer number.
    watch_ends: Mutex<HashMap<u64, crate::access::topics::ViewerBinding>>,
}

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

    use crate::records::perf_number;

    builder
        .on_thread_start(facade_base::perf::thread_started)
        .on_thread_stop(facade_base::perf::thread_stopped);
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
    crate::records::take_clean_end(&framework);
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
    let progress = RecoveryProgress::start();
    let opened = {
        let framework = framework.clone();
        tokio::task::spawn_blocking(move || Store::open(&framework, &held_runs)).await??
    };
    facade_base::perf_mark!("c6.daemon.store_open", "");
    progress.advance();
    startup.advance("store opened")?;
    let readable: std::collections::HashSet<String> = opened
        .records
        .iter()
        .map(|record| record.agent_id.clone())
        .collect();
    let (network_events, network_events_rx) = mpsc::unbounded_channel();
    let machine = wire::ConnectedMachine {
        machine_id: opened.machine_id.clone(),
        boot_id: random_uuid(),
        name: opened.machine_name,
        build: facade_base::build::id(),
        ssh_cleans_processes: facade_base::system::ssh_cleans_processes(Duration::from_secs(1))
            .await,
    };
    let records = Arc::new(Records::new(opened.machine_id, opened.store));
    let network = Network::new(
        records.clone(),
        machine,
        Some(home),
        network_events,
        remove_over_ssh,
    );
    let outside_desktop = base_service::outside_desktop(&framework);
    let (daemon, recovery) = Daemon::new(&framework, records, network, connected, outside_desktop);
    let daemon = Arc::new(daemon);
    if outside_desktop == Some(OutsideDesktop::TaskFailed)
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
        let recovering =
            daemon
                .control
                .recover(recovery, opened.records, &opened.agent_ids, &progress);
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
    daemon.control.restore_guests()?;
    daemon.bus.take_up_messages(&recovered_prompts).await?;
    for back in recovered {
        if let Some(process) = &back.legacy_relay {
            daemon
                .relay_bindings
                .remember_legacy_run(back.agent.id(), process, back.agent.rule());
        }
        daemon
            .control
            .follow_run(back.agent, back.events, back.draining);
    }
    daemon
        .control
        .expire_agents(&time_limits::kept_since(SystemTime::now()))
        .await;
    reports.serve();
    daemon.bus.deliver_results();
    daemon.control.follow_session_names();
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
    let weak_daemon = Arc::downgrade(&daemon);
    daemon.network.start(network_events_rx, move |request| {
        let Some(daemon) = weak_daemon.upgrade() else {
            return false;
        };
        tokio::spawn(async move { daemon.serve_target(request).await });
        true
    })?;
    let (closing, closed) = watch::channel(false);
    let (paused, observed_paused) = watch::channel(false);
    tokio::spawn(daemon.records.lifecycle().clone().exit_when_idle(
        daemon.control.clone(),
        closing,
        observed_paused,
    ));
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

impl Daemon {
    /// The daemon, and what brings back the agents of the one before.
    fn new(
        framework: &Path,
        records: Arc<Records>,
        network: Network,
        connected: Connected,
        outside_desktop: Option<OutsideDesktop>,
    ) -> (Self, Recovery) {
        let store = records.store().clone();
        let network = Arc::new(network);
        let bus = Arc::new(Bus::new(records.clone(), network.clone()));
        let (runtime, recovery) = connected.open(Arc::new(bus.delivery_handle()));
        let control = Control::new(
            records.clone(),
            network.clone(),
            bus.clone(),
            runtime,
            outside_desktop,
        );
        let daemon = Self {
            relay_bindings: crate::access::relays::Bindings::new(store.native_relay_table()),
            results: crate::access::mcp::results_folder(framework),
            watch_ends: Mutex::default(),
            records,
            network,
            bus,
            control: Arc::new(control),
        };
        (daemon, recovery)
    }

    /// The hourly cleanup, in this order: guests not heard from for as long as messages are
    /// kept end, messages kept for 30 days go, then the result files no one can use.
    fn sweep(&self, now: SystemTime) {
        match self.bus.expire(now) {
            Ok(0) => {}
            Ok(deleted) => log(
                "info",
                &format!("deleted {deleted} messages kept for 30 days"),
            ),
            Err(err) => log("warn", &format!("{err:#}")),
        }
        crate::access::mcp::clean_results(&self.results, now, &|number| self.bus.keeps(number));
        self.relay_bindings.sweep();
        if let Err(err) = crate::records::prune(now) {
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
        daemon.control.end_unheard_guests(&before);
        daemon.control.expire_agents(&before).await;
        let sweeping = daemon.clone();
        let _ = tokio::task::spawn_blocking(move || sweeping.sweep(now)).await;
    }
}
