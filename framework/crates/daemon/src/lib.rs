//! Manages agents and serves clients in one Facade home. A client starts the daemon; the daemon
//! starts the keeper for its first run. Each service keeps a copy of every terminal, so either can
//! replace the other after it ends. The daemon recovers readable agent records, exits, checkpoints
//! and screen logs before it accepts clients (`control/runs.rs`), and exits after 30 idle seconds
//! (`records/lifecycle/`).
//!
//! Builds `records`, `network`, `bus`, `control` and `access` in that order. Each module depends
//! only on earlier modules in the list. The daemon then recovers the Facade home, schedules hourly
//! cleanup and starts serving clients.

#![warn(missing_docs, unreachable_pub)]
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

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use facade_base::api_v1::daemon as wire;
use facade_base::model::machine::OutsideDesktop;
use facade_base::service::{self as base_service, Locked, StartupChannel};
use facade_base::startup::DaemonProgress;
use facade_base::system::random_uuid;
use facade_base::test_points::{gate_for_test, pause_for_test};
use facade_kernel::runtime::{DaemonEnd, Runtime};
use tokio::sync::{mpsc, watch};

use crate::access::Access;
use crate::bus::Bus;
use crate::control::{Control, RecoveryProgress};
use crate::network::{Network, RemoveOverSsh};
use crate::records::{Records, Store, log, time_limits};

pub use crate::records::saved;

/// The store schema version used by the scenario tests.
#[cfg(feature = "test-support")]
pub const STORE_SCHEMA_VERSION: i64 = crate::records::SCHEMA_VERSION;

/// How often a running daemon removes what it no longer keeps.
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);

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
    // The clean-end note of the daemon before, if it left one: each screen log is then whole, so
    // recovery goes on writing it, and what the CLIs wrote meanwhile waits in their terminals.
    let end = if base_service::take_clean_end(&framework) {
        DaemonEnd::Clean
    } else {
        DaemonEnd::Unclean
    };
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
    let network = Arc::new(Network::new(
        records.clone(),
        machine,
        Some(home),
        network_events,
        remove_over_ssh,
    ));
    let bus = Arc::new(Bus::new(records.clone(), network.clone()));
    let (runtime, recovery) = connected.open(Arc::new(bus.delivery_handle()));
    let outside_desktop = base_service::outside_desktop(&framework);
    let control = Arc::new(Control::new(
        records.clone(),
        network.clone(),
        bus.clone(),
        runtime,
        outside_desktop,
    ));
    let access = Arc::new(Access::new(
        records.clone(),
        network.clone(),
        bus.clone(),
        control.clone(),
    ));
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
    records.keep_unreadable(opened.agent_ids.difference(&readable).cloned().collect());
    sweep(&bus, &access, SystemTime::now());
    startup.advance("recovering the home")?;
    gate_for_test("before-recovery");
    let recovered_prompts = opened
        .records
        .iter()
        .filter_map(|record| record.prompt)
        .collect::<HashSet<_>>();
    let (recovered, reports) = {
        let recovering =
            control.recover(recovery, opened.records, &opened.agent_ids, end, &progress);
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
    control.restore_guests()?;
    bus.take_up_messages(&recovered_prompts).await?;
    for back in recovered {
        if let Some(process) = &back.legacy_relay {
            access.remember_legacy_run(&back.agent, process);
        }
        control.follow_run(back.agent, back.events, back.draining);
    }
    control
        .expire_agents(&time_limits::kept_since(SystemTime::now()))
        .await;
    reports.serve();
    bus.deliver_results();
    control.follow_session_names();
    tokio::spawn(sweep_every_hour(control.clone(), bus, access.clone()));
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
    let listener = crate::access::bind()?;
    facade_base::perf_mark!("c6.daemon.listening", "");
    // `access` holds a strong reference to the network. The network's callback uses a weak
    // reference to `access` to avoid a cycle.
    let weak_access = Arc::downgrade(&access);
    network.start(network_events_rx, move |request| {
        let Some(access) = weak_access.upgrade() else {
            return false;
        };
        tokio::spawn(async move { access.serve_target(request).await });
        true
    })?;
    let (closing, closed) = watch::channel(false);
    let (paused, observed_paused) = watch::channel(false);
    tokio::spawn(
        records
            .lifecycle()
            .clone()
            .exit_when_idle(control, closing, observed_paused),
    );
    access
        .serve(listener, closed, paused, || {
            facade_base::perf_mark!("c6.daemon.accepting", "");
            startup.ready()?;
            if let Some(channel) = channel.take() {
                channel.started();
            }
            Ok(())
        })
        .await
}

/// Deletes messages more than 30 days old, removes stale relay bindings and prunes the daemon log.
fn sweep(bus: &Bus, access: &Access, now: SystemTime) {
    match bus.expire(now) {
        Ok(0) => {}
        Ok(deleted) => log(
            "info",
            &format!("deleted {deleted} messages kept for 30 days"),
        ),
        Err(err) => log("warn", &format!("{err:#}")),
    }
    access.sweep();
    if let Err(err) = crate::records::prune(now) {
        log(
            "warn",
            &format!("could not prune the daemon's log: {err:#}"),
        );
    }
}

/// Runs once an hour. Removes agents whose runs ended more than 30 days ago and calls [`sweep`].
async fn sweep_every_hour(control: Arc<Control>, bus: Arc<Bus>, access: Arc<Access>) {
    let first = tokio::time::Instant::now() + SWEEP_INTERVAL;
    let mut hours = tokio::time::interval_at(first, SWEEP_INTERVAL);
    loop {
        hours.tick().await;
        let now = SystemTime::now();
        control.expire_agents(&time_limits::kept_since(now)).await;
        let (bus, access) = (bus.clone(), access.clone());
        let _ = tokio::task::spawn_blocking(move || sweep(&bus, &access, now)).await;
    }
}
