//! Manages the connection to the keeper. The connection lock is a leaf lock. Release it before
//! sending a request to the keeper.

mod backoff;
mod client;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant as ClockInstant};

use anyhow::Context;
use facade_base::api_v1::ApiVersion;
use facade_base::api_v1::daemon::KeeperInfo;
use facade_base::api_v1::keeper::{HeldAgent, StartArgs, StopArgs, SyncArgs};
use facade_base::model::agent::Stopper;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::process::ProcessIdentity;
use facade_base::service::{self, Report, Service};
use facade_base::task;
use facade_base::terminal::PtyMaster;
use facade_base::test_points;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use super::registry::{Run, RunRegistry, RunRole, StopState};
use super::{ExitSink, FoundKeeper, READY_WAIT, RunEvent, StartedRun, StopAccepted};
use backoff::RestartBackoff;
use client::{ConnectError, KeeperClient};

/// Recovery's decision about a run missing from the readable records.
pub(in crate::runtime) enum KeeperOnly {
    /// Hold the terminal without changing the unreadable record.
    Unreadable,
    /// Stop the run because no record owns it.
    NoRecord,
}

#[derive(Clone)]
enum Phase {
    Absent,
    Connecting,
    Ready(Arc<KeeperClient>),
}

struct Connection {
    phase: Phase,
    first: Option<Arc<KeeperClient>>,
    identity: Option<ProcessIdentity>,
    build: Option<String>,
    api_version: Option<ApiVersion>,
    requested: bool,
    reservations: usize,
    sent: usize,
    handing_over: bool,
    backoff: RestartBackoff,
    ready_at: Option<ClockInstant>,
}

/// The connection to the keeper. Created once per daemon.
pub(super) struct KeeperLink {
    home: PathBuf,
    /// `framework/` in the home.
    framework: PathBuf,
    events: mpsc::UnboundedSender<RunEvent>,
    connection: Mutex<Connection>,
    changes: watch::Sender<u64>,
    /// The registry shared with [`super::Runs`].
    registry: Arc<RunRegistry>,
    owner: Weak<KeeperLink>,
}

/// Counts a start until registration or failure, including time spent preparing it.
#[must_use = "the start is counted until this is dropped"]
pub(in crate::runtime) struct Reservation {
    link: Arc<KeeperLink>,
    keeper: Mutex<Option<Arc<KeeperClient>>>,
    /// The agent whose start was sent to the keeper.
    sent: Option<String>,
}

impl Reservation {
    /// Waits for readiness, asking the link to start a keeper if absent. Holds no lock while waiting.
    pub(in crate::runtime) async fn wait_for_keeper(&self) -> Result<(), ErrorBody> {
        let keeper = self.link.wait_ready(true).await.ok_or_else(|| {
            ErrorBody::new(
                Reason::Unavailable,
                "The keeper was not ready within 10 seconds; the agent was not started",
            )
        })?;
        *self.keeper.lock().unwrap() = Some(keeper);
        Ok(())
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        {
            let mut state = self.link.connection.lock().unwrap();
            state.reservations -= 1;
            if self.sent.is_some() {
                state.sent -= 1;
            }
        }
        // If the start is still pending here, it failed or the caller stopped waiting for the
        // keeper's reply.
        if let Some(id) = &self.sent {
            self.link.registry.cancel(id);
        }
        self.link.wake();
    }
}

impl KeeperLink {
    /// Creates the link for the Facade home `home` without starting any tasks.
    pub(super) fn new(
        home: PathBuf,
        events: mpsc::UnboundedSender<RunEvent>,
        registry: Arc<RunRegistry>,
    ) -> Arc<KeeperLink> {
        Arc::new_cyclic(|owner| Self {
            framework: home.join("framework"),
            home,
            events,
            owner: owner.clone(),
            registry,
            changes: watch::channel(0).0,
            connection: Mutex::new(Connection {
                phase: Phase::Absent,
                first: None,
                identity: None,
                build: None,
                api_version: None,
                requested: false,
                reservations: 0,
                sent: 0,
                handing_over: false,
                backoff: RestartBackoff::default(),
                ready_at: None,
            }),
        })
    }

    /// Reserves a start synchronously under the connection lock.
    pub(super) fn reserve_start(self: &Arc<Self>) -> Reservation {
        self.connection.lock().unwrap().reservations += 1;
        Reservation {
            link: Arc::clone(self),
            keeper: Mutex::new(None),
            sent: None,
        }
    }

    /// Sends a reserved start and keeps a terminal copy before returning. Waits without locks.
    pub(super) async fn send_start(
        &self,
        mut reservation: Reservation,
        id: &str,
        number: u64,
        args: StartArgs,
        sink: ExitSink,
        credential_digest: Option<[u8; 32]>,
    ) -> Result<StartedRun, ErrorBody> {
        let selected = reservation.keeper.lock().unwrap().clone();
        let keeper = match selected {
            Some(keeper) => keeper,
            None => {
                reservation.wait_for_keeper().await?;
                reservation
                    .keeper
                    .lock()
                    .unwrap()
                    .clone()
                    .expect("keeper was selected")
            }
        };
        self.registry
            .begin(id, number, sink.clone(), credential_digest);
        reservation.sent = Some(id.to_owned());
        self.connection.lock().unwrap().sent += 1;
        let response = keeper.start(&args).await;
        let started = match response {
            Err(error) => {
                if error.uncertain() {
                    keeper.fence();
                }
                Err(error.into())
            }
            Ok((process, master)) => match master.try_clone() {
                Err(error) => {
                    keeper.fence();
                    Err(ErrorBody::new(
                        Reason::Unavailable,
                        format!("Could not keep {id}'s terminal: {error}"),
                    ))
                }
                Ok(copy) => {
                    test_points::gate_for_test("after-run-start-response");
                    let identity = ProcessIdentity {
                        pid: process.pid,
                        birth: process.birth,
                    };
                    self.registry.register(
                        id,
                        Run {
                            identity: identity.clone(),
                            master: copy,
                            exit: None,
                            stop: StopState::None,
                            role: RunRole::Agent,
                            installed: false,
                            number,
                            sink: Some(sink),
                            credential_digest,
                        },
                    );
                    Ok(StartedRun {
                        process: identity,
                        master,
                        credential_digest,
                    })
                }
            },
        };
        drop(reservation);
        if started.is_ok() {
            test_points::pause_for_test("after-run-start");
        }
        started
    }

    /// Asks the keeper to stop this generation, releasing our terminal copy first.
    pub(super) async fn stop(
        &self,
        id: &str,
        run: u64,
        caller: Stopper,
        by_creator: bool,
    ) -> Result<bool, ErrorBody> {
        let keeper = self.wait_ready(false).await.ok_or_else(|| {
            ErrorBody::new(
                Reason::Unavailable,
                format!("The keeper was not ready within 10 seconds; {id} was not stopped"),
            )
        })?;
        let Some((was_stopping, process)) = self.registry.request_stop(id, run)? else {
            return Ok(false);
        };
        let stop = StopAccepted {
            id: id.into(),
            run,
            caller: (!was_stopping).then_some(caller),
        };
        test_points::gate_for_test("before-keeper-stop");
        let result = keeper
            .stop(
                &StopArgs {
                    agent_id: id.into(),
                    creator_stop: (!was_stopping && by_creator).then_some(process),
                },
                Some(stop),
            )
            .await;
        if let Err(error) = result {
            if !was_stopping && !error.uncertain() {
                self.registry.stop_refused(id, run);
            }
            return Err(error.into());
        }
        Ok(true)
    }

    pub(super) fn creator_stopped(&self, id: &str, recovered: Option<&ProcessIdentity>) -> bool {
        recovered
            .cloned()
            .or_else(|| self.registry.identity(id))
            .is_some_and(|process| {
                task::blocking_in_place(|| {
                    facade_base::stop_receipt::exists(&self.framework, id, &process)
                })
                .unwrap_or_else(|error| {
                    facade_base::log::write(
                        "daemon",
                        "warn",
                        &format!("could not read the creator stop of {id}: {error}"),
                    );
                    false
                })
            })
    }

    /// Converts a failed start into cleanup, lets go of its copy of the terminal before the stop,
    /// and asks a ready keeper to stop it in a task.
    pub(super) fn abandon(&self, id: &str) {
        if self.registry.abandon(id) {
            let link = self.owner.upgrade().expect("link is still owned");
            let id = id.to_owned();
            tokio::spawn(async move {
                if let Some(keeper) = link.wait_ready(false).await
                    && let Err(error) = Self::stop_with(&keeper, &id).await
                {
                    facade_base::log::write(
                        "daemon",
                        "warn",
                        &format!("could not ask the keeper to stop {id}: {}", error.message),
                    );
                }
            });
        }
    }

    /// Recovery: obtains a held run's terminal from the startup connection, before readiness.
    pub(super) async fn take_back(&self, held: &HeldAgent) -> Result<PtyMaster, ErrorBody> {
        let keeper = self.recovery_keeper()?;
        Self::terminal(&keeper, held).await
    }

    /// Recovery: retains unreadable runs untouched; asks the keeper to stop unrecorded ones.
    pub(super) async fn take_keeper_only(
        &self,
        held: HeldAgent,
        record: KeeperOnly,
    ) -> Result<(), ErrorBody> {
        let keeper = self.recovery_keeper()?;
        match record {
            KeeperOnly::NoRecord => Self::stop_unrecorded(&keeper, &held.agent_id).await,
            KeeperOnly::Unreadable => {
                let master = Self::terminal(&keeper, &held).await?;
                self.registry.recovered(
                    &held.agent_id,
                    Run {
                        master,
                        identity: ProcessIdentity {
                            pid: held.pid,
                            birth: held.birth.clone(),
                        },
                        exit: None,
                        stop: StopState::from_holder(held.stopping, None),
                        role: RunRole::Unreadable,
                        installed: false,
                        number: 0,
                        sink: None,
                        credential_digest: None,
                    },
                );
                facade_base::log::write(
                    "daemon",
                    "warn",
                    &format!(
                        "leaving {}'s CLI alone: this build cannot read its agent record",
                        held.agent_id
                    ),
                );
                Ok(())
            }
        }
    }

    /// Whether a handover to the keeper is in progress, a run is registered, the keeper is starting
    /// or a start is pending. Acquires each lock separately.
    pub(super) fn busy(&self) -> bool {
        let handing_over = self.connection.lock().unwrap().handing_over;
        if handing_over || !self.registry.is_empty() {
            return true;
        }
        let state = self.connection.lock().unwrap();
        state.reservations > 0 || state.requested || matches!(state.phase, Phase::Connecting)
    }

    /// Reads the last authenticated keeper's process ID and build, retained across reconnects.
    pub(super) fn keeper_info(&self) -> Option<KeeperInfo> {
        let state = self.connection.lock().unwrap();
        Some(KeeperInfo {
            pid: state.identity.as_ref()?.pid,
            build: state.build.clone()?,
        })
    }

    /// Reads the API version selected by the last reconciled keeper.
    pub(super) fn keeper_api_version(&self) -> Option<ApiVersion> {
        self.connection.lock().unwrap().api_version
    }

    /// Finds and authenticates the keeper within this daemon's startup attempt.
    pub(super) async fn find_at_startup(
        &self,
        startup: &facade_base::startup::DaemonProgress,
    ) -> anyhow::Result<FoundKeeper> {
        let mut logged = false;
        'retry: loop {
            let Some(holder) = service::live_holder(&self.framework, Service::Keeper)? else {
                return Ok(FoundKeeper::Absent);
            };
            let pending = self.connect_waiting(&holder, Some(startup));
            tokio::pin!(pending);
            let result = loop {
                if startup.budget().exhausted() {
                    anyhow::bail!(
                        "keeper {} did not finish its startup hello before the deadline",
                        holder.pid
                    );
                }
                tokio::select! {
                    biased;
                    result = &mut pending => break result,
                    _ = tokio::time::sleep_until(
                        (tokio::time::Instant::now() + Duration::from_millis(100))
                            .min(startup.budget().deadline().into())
                    ) => {
                        if service::live_holder(&self.framework, Service::Keeper)?.as_ref() != Some(&holder) {
                            continue 'retry;
                        }
                    }
                }
            };
            match result {
                Ok(keeper) => {
                    test_points::gate_for_test("before-accepting-startup-keeper-hello");
                    if service::live_holder(&self.framework, Service::Keeper)?.as_ref()
                        != Some(&holder)
                    {
                        continue 'retry;
                    }
                    if startup.budget().exhausted() {
                        anyhow::bail!(
                            "keeper {} did not finish its startup hello before the deadline",
                            holder.pid
                        );
                    }
                    self.admit(&keeper);
                    let found = FoundKeeper::Connected {
                        build: keeper.hello.build.clone(),
                        held: keeper.hello.agents.clone(),
                    };
                    let mut state = self.connection.lock().unwrap();
                    state.first = Some(keeper);
                    state.phase = Phase::Connecting;
                    return Ok(found);
                }
                Err(ConnectError::Incompatible { pid }) => {
                    anyhow::bail!(ConnectError::refusal(pid))
                }
                Err(error) => {
                    if !logged {
                        logged = true;
                        facade_base::log::write(
                            "daemon",
                            "warn",
                            &format!(
                                "waiting for keeper {} to accept this daemon: {error}",
                                holder.pid
                            ),
                        );
                    }
                    tokio::time::sleep_until(
                        (tokio::time::Instant::now() + Duration::from_millis(100))
                            .min(startup.budget().deadline().into()),
                    )
                    .await;
                }
            }
        }
    }
    /// Starts the link task after recovery has registered the startup keeper's runs.
    pub(super) fn serve(self: &Arc<Self>) {
        let link = Arc::clone(self);
        tokio::spawn(async move {
            link.run().await;
        });
    }

    fn wake(&self) {
        self.changes.send_modify(|n| *n += 1);
    }

    async fn wait_ready(&self, request: bool) -> Option<Arc<KeeperClient>> {
        let mut changes = self.changes.subscribe();
        let deadline = Instant::now() + READY_WAIT;
        loop {
            let should_wake = {
                let mut state = self.connection.lock().unwrap();
                match &state.phase {
                    Phase::Ready(keeper) => return Some(Arc::clone(keeper)),
                    Phase::Absent if request => {
                        state.requested = true;
                        true
                    }
                    _ => false,
                }
            };
            if should_wake {
                self.wake();
            }
            if tokio::time::timeout_at(deadline, changes.changed())
                .await
                .is_err()
            {
                return None;
            }
        }
    }

    fn recovery_keeper(&self) -> Result<Arc<KeeperClient>, ErrorBody> {
        let state = self.connection.lock().unwrap();
        state
            .first
            .clone()
            .or_else(|| match &state.phase {
                Phase::Ready(keeper) => Some(Arc::clone(keeper)),
                _ => None,
            })
            .ok_or_else(|| ErrorBody::new(Reason::Unavailable, "The keeper is not connected"))
    }

    async fn terminal(keeper: &KeeperClient, held: &HeldAgent) -> Result<PtyMaster, ErrorBody> {
        let args = SyncArgs {
            agent_id: held.agent_id.clone(),
            pid: held.pid,
            birth: held.birth.clone(),
        };
        keeper.take_terminal(&args).await
    }

    async fn stop_with(keeper: &KeeperClient, id: &str) -> Result<(), ErrorBody> {
        keeper
            .stop(
                &StopArgs {
                    agent_id: id.into(),
                    creator_stop: None,
                },
                None,
            )
            .await
            .map_err(ErrorBody::from)
    }

    async fn stop_unrecorded(keeper: &KeeperClient, id: &str) -> Result<(), ErrorBody> {
        facade_base::log::write(
            "daemon",
            "info",
            &format!("stopping {id}'s CLI: it has no live agent record"),
        );
        Self::stop_with(keeper, id).await
    }

    async fn connect(&self, holder: &ProcessIdentity) -> Result<Arc<KeeperClient>, ConnectError> {
        let keeper = self.connect_waiting(holder, None).await?;
        self.admit(&keeper);
        Ok(keeper)
    }

    async fn connect_waiting(
        &self,
        holder: &ProcessIdentity,
        startup: Option<&facade_base::startup::DaemonProgress>,
    ) -> Result<Arc<KeeperClient>, ConnectError> {
        KeeperClient::connect(
            &self.home,
            holder,
            self.events.clone(),
            self.changes.clone(),
            startup,
        )
        .await
    }

    fn admit(&self, keeper: &Arc<KeeperClient>) {
        keeper.ping();
        {
            let mut state = self.connection.lock().unwrap();
            state.identity = Some(keeper.identity.clone());
            state.build = Some(keeper.hello.build.clone());
        }
    }

    fn ready(&self, keeper: Arc<KeeperClient>) {
        {
            let mut state = self.connection.lock().unwrap();
            state.phase = Phase::Ready(Arc::clone(&keeper));
            state.api_version = Some(keeper.hello.api_version);
            state.requested = false;
            state.ready_at = Some(ClockInstant::now());
        }
        keeper.deliver_exits();
        self.wake();
    }

    async fn reconcile(&self, keeper: &KeeperClient) -> Result<(), ErrorBody> {
        let mut changes = self.changes.subscribe();
        while self.connection.lock().unwrap().sent != 0 {
            let _ = changes.changed().await;
        }
        let mut plan = self
            .registry
            .reconcile(keeper.identity.pid, &keeper.hello.agents)?;
        for held in plan.unrecorded {
            Self::stop_unrecorded(keeper, &held.agent_id).await?;
        }
        for (args, master, stop) in self.registry.missing(&keeper.hello.agents)? {
            if let Some(stop) = stop {
                plan.stops.push(stop);
            }
            keeper.give_terminal(&args, master).await?;
        }
        for stop in plan.stops {
            keeper
                .stop(
                    &StopArgs {
                        agent_id: stop.id.clone(),
                        creator_stop: None,
                    },
                    Some(stop),
                )
                .await?;
        }
        Ok(())
    }

    async fn run(self: Arc<Self>) {
        let first = self.connection.lock().unwrap().first.take();
        if let Some(keeper) = first {
            self.finish_connection(keeper, false).await;
        }
        let mut changes = self.changes.subscribe();
        loop {
            let phase = self.connection.lock().unwrap().phase.clone();
            match phase {
                Phase::Connecting => self.reconnect().await,
                Phase::Absent => {
                    let need =
                        self.registry.needs_keeper() || self.connection.lock().unwrap().requested;
                    if need {
                        self.connection.lock().unwrap().phase = Phase::Connecting;
                        self.wake();
                    } else {
                        let _ =
                            tokio::time::timeout(Duration::from_secs(1), changes.changed()).await;
                    }
                }
                Phase::Ready(keeper) => {
                    let mut closed = keeper.closed();
                    let _ = closed.wait_for(|closed| *closed).await;
                    keeper.fence();
                    let need =
                        self.registry.needs_keeper() || self.connection.lock().unwrap().requested;
                    {
                        let mut state = self.connection.lock().unwrap();
                        state.phase = if need {
                            Phase::Connecting
                        } else {
                            Phase::Absent
                        };
                        if let Some(at) = state.ready_at.take() {
                            state.backoff.healthy(at, ClockInstant::now());
                        }
                    }
                    facade_base::log::write(
                        "daemon",
                        "warn",
                        &format!(
                            "the connection to keeper {} closed; reconnecting",
                            keeper.identity.pid
                        ),
                    );
                    self.wake();
                }
            }
        }
    }

    async fn reconnect(&self) {
        let at = self.connection.lock().unwrap().backoff.at.take();
        if let Some(at) = at {
            tokio::time::sleep_until(at.into()).await;
        }
        let last = self.connection.lock().unwrap().identity.take();
        match self.connect_or_start(last).await {
            Ok(keeper) => self.finish_connection(keeper, true).await,
            Err(error) => {
                let delay = self
                    .connection
                    .lock()
                    .unwrap()
                    .backoff
                    .schedule(ClockInstant::now());
                facade_base::log::write(
                    "daemon",
                    "warn",
                    &format!(
                        "could not use a keeper: {error:#}; trying again in {:.1} s",
                        delay.as_secs_f64()
                    ),
                );
            }
        }
    }

    async fn finish_connection(&self, keeper: Arc<KeeperClient>, handover: bool) {
        self.connection.lock().unwrap().handing_over = handover;
        match self.reconcile(&keeper).await {
            Ok(()) => {
                if handover {
                    facade_base::log::write(
                        "daemon",
                        "info",
                        &format!(
                            "keeper {} holds every terminal this daemon holds",
                            keeper.identity.pid
                        ),
                    );
                }
                self.ready(keeper);
            }
            Err(error) => {
                facade_base::log::write(
                    "daemon",
                    "warn",
                    &format!(
                        "could not hand the terminals to keeper {}: {}; reconnecting",
                        keeper.identity.pid, error.message
                    ),
                );
                keeper.fence();
                if handover {
                    self.connection
                        .lock()
                        .unwrap()
                        .backoff
                        .schedule(ClockInstant::now());
                }
            }
        }
        self.connection.lock().unwrap().handing_over = false;
    }

    async fn connect_or_start(
        &self,
        last: Option<ProcessIdentity>,
    ) -> anyhow::Result<Arc<KeeperClient>> {
        if let Some(holder) = service::live_holder(&self.framework, Service::Keeper)
            .context("could not read the keeper lock")?
        {
            return Ok(self.connect(&holder).await?);
        }
        if let Some(last) = last {
            facade_base::log::write(
                "daemon",
                "warn",
                &format!(
                    "keeper {} ended; holding the terminals and starting another",
                    last.pid
                ),
            );
        }
        let home = self.home.clone();
        let candidate =
            tokio::task::spawn_blocking(move || service::start_keeper_for_daemon(&home))
                .await?
                .context("could not start a keeper")?;
        let pid = candidate.pid();
        facade_base::log::write("daemon", "info", &format!("started keeper {pid}"));
        let (report, process) = tokio::task::spawn_blocking(move || {
            let mut candidate = candidate;
            let report = candidate.report(RestartBackoff::STARTUP_REPORT_TIMEOUT);
            (report, candidate.into_process())
        })
        .await?;
        process.reap_in_background();
        match report {
            Some(Report::Started | Report::Contention) => {}
            Some(Report::Failed(message)) => {
                anyhow::bail!("keeper {pid} could not start: {message}")
            }
            Some(Report::Silent) | None => {
                anyhow::bail!("keeper {pid} did not report that it started")
            }
        }
        let holder = service::live_holder(&self.framework, Service::Keeper)
            .context("could not read the keeper lock")?
            .context("no keeper holds the keeper lock")?;
        Ok(self.connect(&holder).await?)
    }
}

#[cfg(test)]
mod tests {
    use facade_base::process::ProcessExit;
    use facade_base::test_support::TestFolder;
    use tokio::io::AsyncBufReadExt;

    use super::*;
    use crate::runtime::runs::registry::RecordedExit;

    /// START-4. A start whose caller stops waiting for the keeper no longer counts as starting. The
    /// daemon does not know the CLI that the keeper may still start for it.
    #[tokio::test]
    async fn a_start_dropped_before_the_keeper_replies_is_canceled() {
        let home = TestFolder::new("dropped-start");
        let registry = Arc::new(RunRegistry::default());
        let events = mpsc::unbounded_channel().0;
        let link = KeeperLink::new(home.to_path_buf(), events, Arc::clone(&registry));
        let mut keeper = link.connect_test_keeper().await;
        let args = StartArgs {
            agent_id: "a1".into(),
            command: vec!["cli".into()],
            env: Default::default(),
            cwd: home.to_string_lossy().into_owned(),
            size: facade_base::api_v1::Size { cols: 80, rows: 24 },
        };
        tokio::select! {
            biased;
            _ = link.send_start(link.reserve_start(), "a1", 1, args, Arc::new(|_| {}), None) => {
                panic!("the keeper has not replied")
            }
            () = std::future::ready(()) => {}
        }
        let mut asked = String::new();
        let sent = tokio::time::timeout(READY_WAIT, keeper.read_line(&mut asked)).await;
        sent.expect("the start was sent").unwrap();
        assert!(asked.contains("agent.start"), "{asked}");

        let dropped = Instant::now();
        registry.starts_settled(READY_WAIT).await;
        assert!(dropped.elapsed() < READY_WAIT, "the start still counts");
        let exit = ProcessExit {
            code: Some(0),
            signal: None,
            reason: None,
            at: "2026-12-28T00:00:00.000Z".into(),
        };
        assert!(matches!(
            registry.record_exit("a1", exit),
            RecordedExit::Unknown
        ));
    }
}
