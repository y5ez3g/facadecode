//! Tracks pending starts and keeps a copy of each registered run's terminal. Retains the first exit
//! report until the daemon saves it, except for runs marked for cleanup. Acquire the lock for runs
//! before the lock for pending starts. Release both before waking waiters or calling an exit sink.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use facade_base::api_v1::keeper::{HeldAgent, SyncArgs};
use facade_base::model::agent::Stopper;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::process::{ProcessExit, ProcessIdentity};
use facade_base::terminal::PtyMaster;
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::runtime::events::RunId;

use super::{ExitSink, RunCredential, RunExit, RunIdentity, StopAccepted, credential_digest};

/// Result of recording an exit; repeated exits never reach an exit sink a second time.
pub(super) enum RecordedExit {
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

#[derive(PartialEq, Eq)]
pub(super) enum RunRole {
    Agent,
    Unreadable,
    Cleanup,
}

pub(super) enum StopState {
    None,
    Requested,
    Confirmed(Option<Stopper>),
}

impl StopState {
    pub(super) fn from_holder(stopping: bool, stopped_by: Option<Stopper>) -> Self {
        if stopping {
            Self::Confirmed(stopped_by)
        } else {
            Self::None
        }
    }
}

pub(super) struct Run {
    pub identity: ProcessIdentity,
    pub master: PtyMaster,
    pub exit: Option<ProcessExit>,
    pub stop: StopState,
    pub role: RunRole,
    /// The agent's record is saved, its terminal installed and the agent listed.
    pub installed: bool,
    pub number: u64,
    /// None where nobody is told of this run.
    pub sink: Option<ExitSink>,
    pub credential_digest: Option<[u8; 32]>,
}

struct PendingStart {
    sink: ExitSink,
    number: u64,
    exit: Option<ProcessExit>,
    credential_digest: Option<[u8; 32]>,
}

enum CredentialState {
    Pending,
    Installed(RunIdentity),
    Ended,
}

/// The daemon's registry of runs and pending starts. Created once per daemon.
#[derive(Default)]
pub(super) struct RunRegistry {
    runs: Mutex<HashMap<String, Run>>,
    pending: Mutex<HashMap<String, PendingStart>>,
    changed: Notify,
}

pub(super) struct Reconciliation {
    pub stops: Vec<StopAccepted>,
    pub unrecorded: Vec<HeldAgent>,
}

impl RunRegistry {
    pub(super) fn begin(
        &self,
        id: &str,
        number: u64,
        sink: ExitSink,
        credential_digest: Option<[u8; 32]>,
    ) {
        self.pending.lock().unwrap().insert(
            id.into(),
            PendingStart {
                sink,
                number,
                exit: None,
                credential_digest,
            },
        );
    }

    pub(super) fn cancel(&self, id: &str) {
        if self.pending.lock().unwrap().remove(id).is_some() {
            self.changed.notify_waiters();
        }
    }

    /// Registers a run the keeper just started and preserves any exit report that arrived before
    /// registration.
    pub(super) fn register(&self, id: &str, mut run: Run) {
        {
            let mut runs = self.runs.lock().unwrap();
            if let Some(start) = self.pending.lock().unwrap().remove(id) {
                run.exit = start.exit;
            }
            runs.insert(id.into(), run);
        }
        self.changed.notify_waiters();
    }

    /// Registers run `number` of agent `id` on a test's terminal, as though the keeper had just
    /// started it.
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn start_on(
        &self,
        id: &str,
        number: u64,
        master: PtyMaster,
        sink: ExitSink,
    ) -> super::StartedRun {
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
        self.register(id, run);
        super::StartedRun {
            process,
            master,
            credential_digest: None,
        }
    }

    /// Registers a run that the keeper already held when the daemon started.
    pub(super) fn recovered(&self, id: &str, run: Run) {
        self.runs.lock().unwrap().insert(id.into(), run);
        self.changed.notify_waiters();
    }

    /// Recovery: keeps a second terminal copy and the run's exit sink. Blocking, no I/O waits.
    pub(super) fn register_recovered(
        &self,
        held: &HeldAgent,
        master: &PtyMaster,
        exit: Option<ProcessExit>,
        number: u64,
        sink: ExitSink,
        stopped_by: Option<Stopper>,
    ) -> std::io::Result<()> {
        let copy = master.try_clone()?;
        self.recovered(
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

    /// Marks the run as installed so the daemon can accept its credential.
    pub(super) fn installed(&self, id: &str, number: u64) {
        if let Some(run) = self.runs.lock().unwrap().get_mut(id)
            && run.number == number
        {
            run.installed = true;
        }
        self.changed.notify_waiters();
    }

    /// Whether an installed run that ended is still held.
    pub(super) fn holds_ended(&self) -> bool {
        let runs = self.runs.lock().unwrap();
        runs.values()
            .any(|run| run.role == RunRole::Agent && run.installed && run.exit.is_some())
    }

    /// Returns the identity of the run that matches `credential`. If the run is still starting,
    /// waits up to `timeout` for it to be installed. Returns `None` if no run matches on the first
    /// check.
    pub(super) async fn verify_credential(
        &self,
        credential: &str,
        timeout: Duration,
    ) -> Result<Option<RunIdentity>, ErrorBody> {
        let digest = credential_digest(credential);
        let deadline = Instant::now() + timeout;
        let mut waited_for_run = false;
        loop {
            let changed = self.changed.notified();
            match self.credential_state(&digest) {
                Some(CredentialState::Installed(identity)) => return Ok(Some(identity)),
                Some(CredentialState::Pending) => waited_for_run = true,
                None if !waited_for_run => return Ok(None),
                None | Some(CredentialState::Ended) => {
                    return Err(ErrorBody::new(
                        Reason::Unavailable,
                        "The run for this relay credential is no longer available",
                    ));
                }
            }
            if tokio::time::timeout_at(deadline, changed).await.is_err() {
                return Err(ErrorBody::new(
                    Reason::Unavailable,
                    "The run for this relay credential is still starting; retry after startup",
                ));
            }
        }
    }

    /// Waits up to `timeout` in total for runs already starting. Stops waiting for a run when its
    /// agent is listed, its start fails or is canceled, or the run ends. Later starts do not extend
    /// the wait.
    pub(super) async fn starts_settled(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        let mut waited_for = self.starting();
        while !waited_for.is_empty() {
            let changed = self.changed.notified();
            let starting = self.starting();
            waited_for.retain(|start| starting.contains(start));
            if waited_for.is_empty() || tokio::time::timeout_at(deadline, changed).await.is_err() {
                return;
            }
        }
    }

    /// Returns the agent ID and run number for each run still starting. This includes requests
    /// awaiting the keeper's reply and registered runs that have neither been listed nor ended.
    fn starting(&self) -> HashSet<(String, u64)> {
        let runs = self.runs.lock().unwrap();
        let pending = self.pending.lock().unwrap();
        let registered = runs
            .iter()
            .filter(|(_, run)| run.role == RunRole::Agent && !run.installed && run.exit.is_none())
            .map(|(id, run)| (id, run.number));
        let asked_for = pending
            .iter()
            .filter(|(_, start)| start.exit.is_none())
            .map(|(id, start)| (id, start.number));
        registered
            .chain(asked_for)
            .map(|(id, number)| (id.clone(), number))
            .collect()
    }

    fn credential_state(&self, digest: &[u8; 32]) -> Option<CredentialState> {
        let runs = self.runs.lock().unwrap();
        if let Some((id, run)) = runs
            .iter()
            .find(|(_, run)| run.credential_digest.as_ref() == Some(digest))
        {
            let state = if run.exit.is_some() || run.role != RunRole::Agent {
                CredentialState::Ended
            } else if run.installed {
                CredentialState::Installed(RunIdentity {
                    agent_id: id.clone(),
                    process: run.identity.clone(),
                    run: RunId(run.number),
                })
            } else {
                CredentialState::Pending
            };
            return Some(state);
        }
        let pending = self.pending.lock().unwrap();
        pending
            .values()
            .find(|start| start.credential_digest.as_ref() == Some(digest))
            .map(|start| {
                if start.exit.is_some() {
                    CredentialState::Ended
                } else {
                    CredentialState::Pending
                }
            })
    }

    pub(super) fn restore_credential(
        &self,
        held: &HeldAgent,
        number: u64,
        credential: RunCredential,
    ) -> bool {
        if credential.process.pid != held.pid || credential.process.birth != held.birth {
            return false;
        }
        let mut runs = self.runs.lock().unwrap();
        let Some(run) = runs.get_mut(&held.agent_id).filter(|run| {
            run.role == RunRole::Agent
                && run.installed
                && run.exit.is_none()
                && run.identity == credential.process
                && run.number == number
        }) else {
            return false;
        };
        run.credential_digest = Some(credential.digest);
        true
    }

    /// Returns the process identity for agent `id` if its run is registered and no exit has been
    /// reported.
    pub(super) fn running_process(&self, id: &str) -> Option<ProcessIdentity> {
        let runs = self.runs.lock().unwrap();
        let run = runs.get(id)?;
        run.exit.is_none().then(|| run.identity.clone())
    }

    pub(super) fn identity(&self, id: &str) -> Option<ProcessIdentity> {
        self.runs
            .lock()
            .unwrap()
            .get(id)
            .map(|run| run.identity.clone())
    }

    pub(super) fn request_stop(
        &self,
        id: &str,
        number: u64,
    ) -> Result<Option<(bool, ProcessIdentity)>, ErrorBody> {
        let request = {
            let mut runs = self.runs.lock().unwrap();
            let run = runs.get_mut(id).ok_or_else(|| {
                ErrorBody::new(
                    Reason::NotFound,
                    format!("Agent {id} has no terminal to stop; no stop request was sent"),
                )
            })?;
            if run.exit.is_some() || run.number != number {
                return Ok(None);
            }
            run.master.let_go_before_stop();
            let was_stopping = !matches!(run.stop, StopState::None);
            if !was_stopping {
                run.stop = StopState::Requested;
            }
            (was_stopping, run.identity.clone())
        };
        self.changed.notify_waiters();
        Ok(Some(request))
    }

    pub(super) fn stop_refused(&self, id: &str, number: u64) {
        if let Some(run) = self.runs.lock().unwrap().get_mut(id)
            && run.number == number
            && matches!(run.stop, StopState::Requested)
        {
            run.stop = StopState::None;
        }
    }

    pub(super) fn stop_in_progress(&self, id: &str, number: u64) -> bool {
        self.runs
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|run| run.number == number && !matches!(run.stop, StopState::None))
    }

    pub(super) fn confirm_stop(&self, stop: StopAccepted) {
        if let Some(run) = self.runs.lock().unwrap().get_mut(&stop.id)
            && run.number == stop.run
            && run.exit.is_none()
            && !matches!(run.stop, StopState::Confirmed(_))
        {
            run.stop = StopState::Confirmed(stop.caller);
        }
    }

    /// Records the first exit report for a registered run or a pending start. Calls the exit sink,
    /// if any, after releasing the registry locks.
    pub(super) fn record_exit(&self, id: &str, exit: ProcessExit) -> RecordedExit {
        let (outcome, delivery) = {
            let mut runs = self.runs.lock().unwrap();
            match runs.get_mut(id) {
                Some(run) => {
                    if run.exit.is_some() {
                        return RecordedExit::Repeated;
                    }
                    run.exit = Some(exit.clone());
                    facade_base::test_points::mark_for_test("recorded-run-exit");
                    let delivery = run.sink.clone().map(|sink| {
                        let (stopped, stopped_by) = match &mut run.stop {
                            StopState::Confirmed(caller) => (true, caller.take()),
                            _ => (false, None),
                        };
                        (
                            sink,
                            RunExit {
                                run: run.number,
                                exit,
                                stopped,
                                stopped_by,
                            },
                        )
                    });
                    let result = if run.role == RunRole::Cleanup {
                        RecordedExit::Dropped
                    } else {
                        RecordedExit::Kept
                    };
                    (result, delivery)
                }
                None => {
                    let mut pending = self.pending.lock().unwrap();
                    let Some(start) = pending.get_mut(id) else {
                        return RecordedExit::Unknown;
                    };
                    if start.exit.is_some() {
                        return RecordedExit::Repeated;
                    }
                    start.exit = Some(exit.clone());
                    facade_base::test_points::mark_for_test("exit-before-registration");
                    (
                        RecordedExit::Kept,
                        Some((
                            Arc::clone(&start.sink),
                            RunExit {
                                run: start.number,
                                exit,
                                stopped: false,
                                stopped_by: None,
                            },
                        )),
                    )
                }
            }
        };
        self.changed.notify_waiters();
        if let Some((sink, event)) = delivery {
            sink(event);
        }
        outcome
    }

    /// Whether the registry still holds an ended run for agent `id`.
    pub(super) fn has_ended(&self, id: &str) -> bool {
        let runs = self.runs.lock().unwrap();
        runs.get(id).is_some_and(|run| run.exit.is_some())
    }

    /// Releases an ended run synchronously; a running run remains held.
    pub(super) fn release(&self, id: &str) -> bool {
        let removed = {
            let mut runs = self.runs.lock().unwrap();
            if runs.get(id).is_some_and(|run| run.exit.is_some()) {
                runs.remove(id);
                true
            } else {
                false
            }
        };
        self.changed.notify_waiters();
        removed
    }

    pub(super) fn abandon(&self, id: &str) -> bool {
        let found = {
            let mut runs = self.runs.lock().unwrap();
            match runs.get_mut(id) {
                Some(run) => {
                    run.role = RunRole::Cleanup;
                    run.sink = None;
                    run.stop = StopState::Requested;
                    run.master.let_go_before_stop();
                    true
                }
                None => false,
            }
        };
        self.cancel(id);
        self.changed.notify_waiters();
        found
    }

    /// Marks the removed agent's run for cleanup so it can be released when it ends.
    pub(super) fn remove(&self, id: &str) {
        if let Some(run) = self.runs.lock().unwrap().get_mut(id) {
            run.role = RunRole::Cleanup;
        }
    }

    /// Waits for the previous run to end and be released, up to the caller's deadline.
    pub(super) async fn ended_run_released(&self, id: &str, deadline: Instant) -> bool {
        loop {
            let changed = self.changed.notified();
            if !self.runs.lock().unwrap().contains_key(id) {
                return true;
            }
            if tokio::time::timeout_at(deadline, changed).await.is_err() {
                return false;
            }
        }
    }

    pub(super) fn needs_keeper(&self) -> bool {
        self.runs
            .lock()
            .unwrap()
            .values()
            .any(|run| run.exit.is_none())
    }

    /// Whether the registry is empty. An ended run still counts until it is released.
    pub(super) fn is_empty(&self) -> bool {
        self.runs.lock().unwrap().is_empty()
    }

    /// Returns the ID of an agent whose run has ended but whose record this build cannot read.
    pub(super) fn unreadable_record(&self) -> Option<String> {
        let runs = self.runs.lock().unwrap();
        runs.iter()
            .find(|(_, run)| run.role == RunRole::Unreadable && run.exit.is_some())
            .map(|(id, _)| id.clone())
    }

    pub(super) fn reconcile(
        &self,
        keeper: u32,
        inventory: &[HeldAgent],
    ) -> Result<Reconciliation, ErrorBody> {
        let mut runs = self.runs.lock().unwrap();
        let mut plan = Reconciliation {
            stops: vec![],
            unrecorded: vec![],
        };
        for held in inventory {
            if let Some(run) = runs.get_mut(&held.agent_id) {
                if run.identity
                    != (ProcessIdentity {
                        pid: held.pid,
                        birth: held.birth.clone(),
                    })
                {
                    return Err(ErrorBody::new(
                        Reason::Internal,
                        format!(
                            "Keeper {keeper} holds {} for another process",
                            held.agent_id
                        ),
                    ));
                }
                if held.stopping {
                    if !matches!(run.stop, StopState::Confirmed(_)) {
                        run.stop = StopState::Confirmed(None);
                    }
                } else if !matches!(run.stop, StopState::None) {
                    plan.stops.push(StopAccepted {
                        id: held.agent_id.clone(),
                        run: run.number,
                        caller: None,
                    });
                }
            } else {
                plan.unrecorded.push(held.clone());
            }
        }
        Ok(plan)
    }

    pub(super) fn missing(
        &self,
        inventory: &[HeldAgent],
    ) -> Result<Vec<(SyncArgs, PtyMaster, Option<StopAccepted>)>, ErrorBody> {
        let runs = self.runs.lock().unwrap();
        let mut terminals = Vec::new();
        let present: HashSet<_> = inventory
            .iter()
            .map(|held| held.agent_id.as_str())
            .collect();
        for (id, run) in runs.iter() {
            if run.exit.is_some() || present.contains(id.as_str()) {
                continue;
            }
            let master = run.master.try_clone().map_err(|error| {
                ErrorBody::new(
                    Reason::Unavailable,
                    format!("Could not duplicate the terminal for {id}: {error}"),
                )
            })?;
            terminals.push((
                SyncArgs {
                    agent_id: id.clone(),
                    pid: run.identity.pid,
                    birth: run.identity.birth.clone(),
                },
                master,
                (!matches!(run.stop, StopState::None)).then(|| StopAccepted {
                    id: id.clone(),
                    run: run.number,
                    caller: None,
                }),
            ));
        }
        Ok(terminals)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_secs(10);

    /// Creates a test run with the given run number and a test terminal, as if the keeper had just
    /// replied.
    fn run(number: u64) -> Run {
        let (master, _cli) = facade_base::terminal::test_terminal(80, 24).unwrap();
        Run {
            identity: facade_base::process::own_identity().unwrap(),
            master,
            exit: None,
            stop: StopState::None,
            role: RunRole::Agent,
            installed: false,
            number,
            sink: None,
            credential_digest: None,
        }
    }

    /// START-4. The wait ends when all runs that were starting have been listed, canceled or ended,
    /// or when the timeout expires. Later starts do not extend the wait.
    #[tokio::test(start_paused = true)]
    async fn starts_settled_waits_only_for_the_runs_already_starting() {
        let runs = Arc::new(RunRegistry::default());
        let begin = |id: &str, number| runs.begin(id, number, Arc::new(|_| {}), None);
        begin("listed", 1);
        begin("canceled", 2);
        begin("ended", 3);
        let began = Instant::now();
        let wait = tokio::spawn({
            let runs = Arc::clone(&runs);
            async move { runs.starts_settled(LIMIT).await }
        });
        let still_waits = async || {
            tokio::task::yield_now().await;
            !wait.is_finished()
        };
        assert!(still_waits().await);
        begin("later", 4);
        runs.register("listed", run(1));
        assert!(still_waits().await, "registered, and not listed yet");
        runs.installed("listed", 1);
        assert!(still_waits().await, "two runs are still starting");
        runs.cancel("canceled");
        assert!(still_waits().await, "one run is still starting");
        let exit = ProcessExit {
            code: Some(0),
            signal: None,
            reason: None,
            at: "2026-11-10T00:00:00.000Z".into(),
        };
        runs.record_exit("ended", exit);
        wait.await.unwrap();
        assert_eq!(
            began.elapsed(),
            Duration::ZERO,
            "\"later\" is not waited for"
        );

        runs.starts_settled(LIMIT).await;
        assert_eq!(began.elapsed(), LIMIT, "\"later\" is still starting");
        runs.cancel("later");
        runs.starts_settled(LIMIT).await;
        assert_eq!(began.elapsed(), LIMIT, "no run is starting");
    }
}
