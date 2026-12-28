//! Owns keeper connectivity and terminal ownership. Registry locks precede pending-start locks;
//! the keeper connection lock is a leaf. No socket request or exit sink runs with those locks held.

mod backoff;
mod client;
mod registry;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant as ClockInstant};

use anyhow::Context;
use facade_base::api_v1::ApiVersion;
use facade_base::api_v1::daemon::KeeperInfo;
use facade_base::api_v1::keeper::{HeldAgent, StartArgs, StopArgs, SyncArgs};
use facade_base::model::agent::Stopper;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::process::{ProcessExit, ProcessIdentity};
use facade_base::service::{self, Report, Service};
use facade_base::task;
use facade_base::terminal::PtyMaster;
use facade_base::test_points;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use super::{
    ExitSink, FoundKeeper, RunCredential, RunEvent, RunExit, RunIdentity, StartedRun, StopAccepted,
};
use backoff::RestartBackoff;
use client::{ConnectError, KeeperClient};
use registry::{Run, RunRegistry, RunRole, StopState};

const READY_WAIT: Duration = Duration::from_secs(10);

/// Result of recording an exit; repeated exits never reach an exit sink a second time.
pub(crate) enum RecordedExit {
    /// Neither a registered run nor a pending start owns this ID.
    Unknown,
    /// The first exit was already retained and delivered.
    Repeated,
    /// Retained until it is saved.
    Kept,
    /// An exit report for a run marked for cleanup. The daemon does not save this report, so the
    /// run can now be released.
    Dropped,
}

/// Recovery's decision about a run missing from the readable records.
pub(crate) enum KeeperOnly {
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

/// Keeper link and all terminals retained for reconnection. Created once per daemon.
pub(crate) struct KeeperLink {
    home: PathBuf,
    /// `framework/` in the home.
    framework: PathBuf,
    events: mpsc::UnboundedSender<RunEvent>,
    connection: Mutex<Connection>,
    changes: watch::Sender<u64>,
    runs: RunRegistry,
    owner: Weak<KeeperLink>,
}

/// Counts a start until registration or failure, including time spent preparing it.
#[must_use = "the start is counted until this is dropped"]
pub(crate) struct Reservation {
    link: Arc<KeeperLink>,
    keeper: Mutex<Option<Arc<KeeperClient>>>,
    /// The agent whose start was sent to the keeper.
    sent: Option<String>,
}

impl Reservation {
    /// Waits for readiness, asking the link to start a keeper if absent. Holds no lock while waiting.
    pub(crate) async fn wait_for_keeper(&self) -> Result<(), ErrorBody> {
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
            self.link.runs.cancel(id);
        }
        self.link.wake();
    }
}

impl KeeperLink {
    /// Creates terminal ownership and the connection's leaf lock for the Facade home `home`; starts
    /// no task yet.
    pub(crate) fn new(home: PathBuf, events: mpsc::UnboundedSender<RunEvent>) -> Arc<KeeperLink> {
        Arc::new_cyclic(|owner| Self {
            framework: home.join("framework"),
            home,
            events,
            owner: owner.clone(),
            runs: RunRegistry::default(),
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
    pub(crate) fn reserve_start(self: &Arc<Self>) -> Reservation {
        self.connection.lock().unwrap().reservations += 1;
        Reservation {
            link: Arc::clone(self),
            keeper: Mutex::new(None),
            sent: None,
        }
    }

    /// Sends a reserved start and keeps a terminal copy before returning. Waits without locks.
    pub(crate) async fn send_start(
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
        self.runs.begin(id, number, sink.clone(), credential_digest);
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
                    self.runs.register(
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
    pub(crate) async fn stop(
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
        let Some((was_stopping, process)) = self.runs.request_stop(id, run)? else {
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
                self.runs.stop_refused(id, run);
            }
            return Err(error.into());
        }
        Ok(true)
    }

    pub(crate) fn stop_in_progress(&self, id: &str, run: u64) -> bool {
        self.runs.stop_in_progress(id, run)
    }

    pub(crate) fn confirm_stop(&self, stop: StopAccepted) {
        self.runs.confirm_stop(stop);
    }

    pub(crate) fn creator_stopped(&self, id: &str, recovered: Option<&ProcessIdentity>) -> bool {
        recovered
            .cloned()
            .or_else(|| self.runs.identity(id))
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

    /// Records the first exit and invokes its sink after releasing registry and pending locks.
    pub(crate) fn record_exit(&self, id: &str, exit: ProcessExit) -> RecordedExit {
        self.runs.exit(id, exit)
    }

    /// Registers run `number` of agent `id` on a test's terminal, as though the keeper had just
    /// started it.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn start_on(
        &self,
        id: &str,
        number: u64,
        master: PtyMaster,
        sink: ExitSink,
    ) -> StartedRun {
        let process = facade_base::process::own_identity().unwrap();
        let run = Run {
            identity: process.clone(),
            master: master.try_clone().unwrap(),
            exit: None,
            stop: StopState::None,
            role: RunRole::Agent,
            installed: false,
            number,
            sink: Some(sink),
            credential_digest: None,
        };
        self.runs.register(id, run);
        StartedRun {
            process,
            master,
            credential_digest: None,
        }
    }

    /// Lets the run's credential count. Takes the registry lock.
    pub(crate) fn installed(&self, id: &str, number: u64) {
        self.runs.installed(id, number);
    }

    /// Whether an installed run that ended is still held.
    pub(crate) fn holds_ended(&self) -> bool {
        self.runs.holds_ended()
    }

    /// Waits up to the keeper readiness interval for the credential's run to be installed.
    pub(crate) async fn verify_credential(
        &self,
        credential: &str,
    ) -> Result<Option<RunIdentity>, ErrorBody> {
        self.runs.verify_credential(credential, READY_WAIT).await
    }

    /// Waits for runs already starting, using the same timeout as the keeper readiness check.
    pub(crate) async fn starts_settled(&self) {
        self.runs.starts_settled(READY_WAIT).await;
    }

    /// Whether the registry still holds an ended run for agent `id`.
    pub(crate) fn has_ended(&self, id: &str) -> bool {
        self.runs.has_ended(id)
    }

    /// Releases an ended run synchronously; a running run remains held.
    pub(crate) fn release(&self, id: &str) -> bool {
        self.runs.release(id)
    }

    /// Converts a failed start into cleanup, lets go of its copy of the terminal before the stop,
    /// and asks a ready keeper to stop it in a task.
    pub(crate) fn abandon(&self, id: &str) {
        if self.runs.abandon(id) {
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

    /// Marks the removed agent's run for cleanup so it can be released when it ends.
    pub(crate) fn remove(&self, id: &str) {
        self.runs.remove(id);
    }

    /// Waits for the previous run to end and be released, up to the caller's deadline.
    pub(crate) async fn ended_run_released(&self, id: &str, deadline: Instant) -> bool {
        self.runs.ended_run_released(id, deadline).await
    }

    /// Reads the identity of a run still running under the registry lock.
    pub(crate) fn running_process(&self, id: &str) -> Option<ProcessIdentity> {
        self.runs.process(id)
    }

    /// Recovery: obtains a held run's terminal from the startup connection, before readiness.
    pub(crate) async fn take_back(&self, held: &HeldAgent) -> Result<PtyMaster, ErrorBody> {
        let keeper = self.recovery_keeper()?;
        Self::terminal(&keeper, held).await
    }

    /// Recovery: keeps a second terminal copy and the run's exit sink. Blocking, no I/O waits.
    pub(crate) fn register_recovered(
        &self,
        held: &HeldAgent,
        master: &PtyMaster,
        exit: Option<ProcessExit>,
        number: u64,
        sink: ExitSink,
        stopped_by: Option<Stopper>,
    ) -> std::io::Result<()> {
        let copy = master.try_clone()?;
        self.runs.recovered(
            &held.agent_id,
            Run {
                master: copy,
                identity: ProcessIdentity {
                    pid: held.pid,
                    birth: held.birth.clone(),
                },
                exit,
                stop: StopState::from_holder(held.stopping, stopped_by),
                role: RunRole::Agent,
                installed: true,
                number,
                sink: Some(sink),
                credential_digest: None,
            },
        );
        Ok(())
    }

    pub(crate) fn restore_credential(
        &self,
        held: &HeldAgent,
        number: u64,
        credential: RunCredential,
    ) -> bool {
        self.runs.restore_credential(held, number, credential)
    }

    /// Recovery: retains unreadable runs untouched; asks the keeper to stop unrecorded ones.
    pub(crate) async fn take_keeper_only(
        &self,
        held: HeldAgent,
        record: KeeperOnly,
    ) -> Result<(), ErrorBody> {
        let keeper = self.recovery_keeper()?;
        match record {
            KeeperOnly::NoRecord => Self::stop_unrecorded(&keeper, &held.agent_id).await,
            KeeperOnly::Unreadable => {
                let master = Self::terminal(&keeper, &held).await?;
                self.runs.recovered(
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
    pub(crate) fn busy(&self) -> bool {
        let handing_over = self.connection.lock().unwrap().handing_over;
        if handing_over || !self.runs.is_empty() {
            return true;
        }
        let state = self.connection.lock().unwrap();
        state.reservations > 0 || state.requested || matches!(state.phase, Phase::Connecting)
    }

    /// Returns the ID of an agent whose run has ended but whose record this build cannot read.
    pub(crate) fn unreadable_record(&self) -> Option<String> {
        self.runs.unreadable_record()
    }

    /// Reads the last authenticated keeper's process ID and build, retained across reconnects.
    pub(crate) fn keeper_info(&self) -> Option<KeeperInfo> {
        let state = self.connection.lock().unwrap();
        Some(KeeperInfo {
            pid: state.identity.as_ref()?.pid,
            build: state.build.clone()?,
        })
    }

    /// Reads the API version selected by the last reconciled keeper.
    pub(crate) fn keeper_api_version(&self) -> Option<ApiVersion> {
        self.connection.lock().unwrap().api_version
    }

    /// Finds and authenticates the keeper within this daemon's startup attempt.
    pub(crate) async fn find_at_startup(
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
    pub(crate) fn serve(self: &Arc<Self>) {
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
            .runs
            .reconcile(keeper.identity.pid, &keeper.hello.agents)?;
        for held in plan.unrecorded {
            Self::stop_unrecorded(keeper, &held.agent_id).await?;
        }
        for (args, master, stop) in self.runs.missing(&keeper.hello.agents)? {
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
                        self.runs.needs_keeper() || self.connection.lock().unwrap().requested;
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
                        self.runs.needs_keeper() || self.connection.lock().unwrap().requested;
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
    use facade_base::test_support::TestFolder;
    use tokio::io::AsyncBufReadExt;

    use super::*;

    /// START-4. A start whose caller stops waiting for the keeper no longer counts as starting. The
    /// daemon does not know the CLI that the keeper may still start for it.
    #[tokio::test]
    async fn a_start_dropped_before_the_keeper_replies_is_canceled() {
        let home = TestFolder::new("dropped-start");
        let link = KeeperLink::new(home.to_path_buf(), mpsc::unbounded_channel().0);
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
        link.starts_settled().await;
        assert!(dropped.elapsed() < READY_WAIT, "the start still counts");
        let exit = ProcessExit {
            code: Some(0),
            signal: None,
            reason: None,
            at: "2026-12-28T00:00:00.000Z".into(),
        };
        assert!(matches!(
            link.record_exit("a1", exit),
            RecordedExit::Unknown
        ));
    }
}
