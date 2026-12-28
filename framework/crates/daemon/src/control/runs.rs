//! Tracks each run, saves its session and exit, and looks up the session name. Recovers runs from
//! the previous daemon.
//!
//! Startup recovery: before any client is served, every agent the store keeps comes back. The
//! messages the daemon before this one left pending are taken up after that, in `bus/mod.rs`.
//!
//! An agent's record meets the keeper's run of the same ID, if the keeper holds one:
//!
//! | Record | Keeper's run | The agent comes back |
//! |---|---|---|
//! | Readable, with exit | Its recorded process | Ended with the saved exit; the run is released once its output drains |
//! | Readable, with exit | Another process | As a resume the daemon before did not commit: its process is committed first |
//! | Readable, no exit | Held | Running, its terminal taken back and its screen recovered |
//! | Readable, no exit | None | Ended as `terminal_closed`; the recorded process ID is never signalled |
//! | None | Held | Not at all: the run is stopped |
//! | Unreadable | Held | Not listed; its terminal is held and its files stay |
//!
//! At most 16 agents recover at once. A running agent whose CLI reports its session reads it once
//! and commits a changed one before serving, then keeps following it.
//!
//! The runtime brings the agents back and takes what the keeper holds. What it finds that a record
//! does not say is committed here, before that agent is installed and listed.
//!
//! Each installed run has one task that takes its events in order. What an event asks to be saved
//! is saved in a task of its own, so that changes go out meanwhile. The run waits for it: no resume
//! and no removal begins before the exit is saved.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use facade_base::model::agent::{
    AgentRef, AgentsUpdate, ManagedAgent, ManagedAgentState, Stopper, ToolsState,
};
use facade_base::model::error::ErrorBody;
use facade_base::process::{ProcessIdentity, ProcessState};
use facade_base::task::blocking_in_place;
use facade_base::test_points::{gate_for_test, pause_for_test};
use facade_kernel::interface::entries;
use facade_kernel::interface::history::SavedSession;
use facade_kernel::runtime::{
    DaemonEnd, Event, Events, Installed, KeeperReports, KnownAgent, KnownAgents, Receipt,
    Recovered, RecoveredRun, Recovery, RunCredential, RunEnd, RunId, SavedRun, SessionUpdate,
    StartSlot,
};
use tokio::sync::{OnceCell, broadcast};

use crate::control::{Control, launch};
use crate::records::{
    AgentHandle, AgentRecord, Work, WorkGuard, api, catalog, cli_if_valid, handed_over_cleanly, log,
};

/// The wait before an exit that could not be saved is saved again, doubled each time up to the
/// longest.
const EXIT_RETRY: Duration = Duration::from_millis(500);
const LONGEST_EXIT_RETRY: Duration = Duration::from_secs(30);

/// How far recovery has come, counted in steps.
pub(crate) struct RecoveryProgress {
    steps: Arc<AtomicU64>,
}

impl RecoveryProgress {
    pub(crate) fn start() -> RecoveryProgress {
        RecoveryProgress {
            steps: Arc::new(AtomicU64::new(0)),
        }
    }

    pub(crate) fn count(&self) -> u64 {
        self.steps.load(Ordering::Relaxed)
    }

    pub(crate) fn advance(&self) {
        self.steps.fetch_add(1, Ordering::Relaxed);
    }

    /// Counts a step each time it is called, from any thread.
    fn step(&self) -> Arc<dyn Fn() + Send + Sync> {
        let steps = self.steps.clone();
        Arc::new(move || {
            steps.fetch_add(1, Ordering::Relaxed);
        })
    }
}

/// An agent that is back and listed, and what its run reports from now on.
pub(crate) struct RecoveredAgent {
    pub(crate) agent: AgentHandle,
    pub(crate) events: Events,
    /// Its exit is saved, and its last output is still to be read.
    pub(crate) draining: bool,
    /// The process identity of a committed run whose saved identity matches the keeper's. A relay
    /// that predates relay bindings may still serve this run (SEC-25).
    pub(crate) legacy_relay: Option<ProcessIdentity>,
}

type LoginEnvironment = (BTreeMap<String, String>, String);
pub(super) type ResumeLogin = OnceCell<Result<LoginEnvironment, ErrorBody>>;

enum SessionNameRead {
    /// The committed session ID can reach this task before the actor applies it.
    Captured(String),
    Refresh,
    IfMissing,
}

impl Control {
    /// Recovers and lists every readable agent at once. Takes every run the keeper holds, those of
    /// unreadable records too, and stops the ones without a record; deletes screen and run folders
    /// without records. What the keeper reports waits until it is served. Fails where a terminal
    /// cannot be taken back from the keeper.
    pub(crate) async fn recover(
        &self,
        recovery: Recovery,
        records: Vec<AgentRecord>,
        agent_ids: &HashSet<String>,
        progress: &RecoveryProgress,
    ) -> anyhow::Result<(Vec<RecoveredAgent>, KeeperReports)> {
        let known = KnownAgents {
            readable: records.iter().map(|record| self.known(record)).collect(),
            unreadable: (agent_ids.iter())
                .filter(|id| self.records.is_unreadable(id))
                .cloned()
                .collect(),
        };
        let end = if handed_over_cleanly() {
            DaemonEnd::Clean
        } else {
            DaemonEnd::Unclean
        };
        let mut records: HashMap<String, AgentRecord> = records
            .into_iter()
            .map(|record| (record.agent_id.clone(), record))
            .collect();
        let (back, reports) = recovery.recover(known, end, progress.step()).await?;
        let mut installed = Vec::new();
        for agent in back {
            let record = records.remove(agent.id());
            let record = record.expect("only recorded agents come back");
            installed.push(self.install_recovered(agent, record)?);
        }
        let agents: Vec<_> = installed.iter().map(|(agent, ..)| agent.clone()).collect();
        let recovered = self.records.list(agents, None, || {
            let listed = installed.into_iter();
            let listed = listed.map(
                |(agent, installed, draining, legacy_relay)| RecoveredAgent {
                    agent,
                    events: installed.mark_listed(),
                    draining,
                    legacy_relay,
                },
            );
            listed.collect()
        });
        Ok((recovered, reports))
    }

    /// What the runtime needs to know of a record.
    fn known(&self, record: &AgentRecord) -> KnownAgent {
        let creator_machine = record.creator_machine_id.as_deref();
        KnownAgent {
            id: record.agent_id.clone(),
            rule: record.rule.clone(),
            cwd: record.cwd.clone(),
            pid: record.pid,
            birth: record.run_birth.clone(),
            exit: record.exit.clone(),
            session: record.session.clone(),
            created_at: record.created_at.clone(),
            creator: record.creator.as_ref().map(|creator| {
                Stopper::agent(&AgentRef {
                    agent_id: creator.clone(),
                    machine_id: creator_machine
                        .unwrap_or(self.records.machine_id())
                        .to_owned(),
                })
            }),
            creator_stopped: record.creator_stop,
        }
    }

    /// Commits any resume the previous daemon left unsaved, tries to save any session change and
    /// installs the recovered agent. Also reports whether the exit is saved but output remains to
    /// be read, and returns the run's process identity if a legacy relay may still serve it.
    fn install_recovered(
        &self,
        recovered: Recovered,
        mut record: AgentRecord,
    ) -> anyhow::Result<(AgentHandle, Installed, bool, Option<ProcessIdentity>)> {
        let id = record.agent_id.clone();
        let facts = recovered.facts();
        let (mut credential, mut slot, mut legacy_relay) = (None, None, None);
        if let RecoveredRun::Running {
            process,
            unsaved_resume,
            starting,
        } = &facts.run
        {
            if *unsaved_resume {
                // The keeper's run is the agent's now, with the last committed YOLO setting.
                blocking_in_place(|| {
                    self.records
                        .store()
                        .record_restart(&id, process, record.yolo, None, None, None)
                })?;
                log(
                    "info",
                    &format!("committed the resumed run of {id}, process {}", process.pid),
                );
            }
            let kept = blocking_in_place(|| {
                self.records.store().adopt_legacy_run(&id, process)?;
                self.records.store().relay_run(&id)
            })?
            .filter(|kept| kept.version == 3);
            if kept.as_ref().is_some_and(|kept| kept.process == *process)
                && record.pid == process.pid
                && record.run_birth.as_deref() == Some(process.birth.as_str())
                && !unsaved_resume
            {
                legacy_relay = Some(process.clone());
            }
            credential = kept.and_then(|kept| {
                Some(RunCredential {
                    digest: kept.digest?,
                    process: kept.process,
                })
            });
            slot = starting.then(|| StartSlot::new(self.startup_slots.restore()));
        }
        let session = match &facts.session {
            SessionUpdate::Unchanged => record.session.clone(),
            SessionUpdate::Cleared => None,
            SessionUpdate::Changed(session) => Some(session.clone()),
        };
        if session != record.session {
            match blocking_in_place(|| self.records.store().record_session(&id, session.as_deref()))
            {
                Ok(()) => record.session = session,
                Err(error) => log("warn", &format!("{error:#}; trying again on the next read")),
            }
        }
        let draining = facts.run == RecoveredRun::Draining;
        let installed = recovered.install(SavedRun {
            session: record.session,
            launch_command: blocking_in_place(|| self.records.store().launch_command(&id))?,
            credential,
            slot,
        })?;
        let agent = ManagedAgent {
            address: None,
            label: None,
            unreachable: false,
            agent_id: id,
            name: record.name,
            cli: record.cli,
            location_id: record.location_id,
            cwd: record.cwd,
            machine_id: self.records.machine_id().to_owned(),
            windows: record.windows,
            location_source_window: record.location_source_window,
            created_at: record.created_at,
            creator: record.creator,
            creator_machine_id: record.creator_machine_id,
            root: record.root,
            root_machine_id: Some(record.root_machine_id),
            yolo: record.yolo,
            guest: false,
            // The runtime says the rest.
            pid: None,
            process: ProcessState::Ended,
            cols: None,
            rows: None,
            exit: None,
            session: None,
            state: ManagedAgentState::Unknown,
            state_detail: None,
            said: None,
            tools_state: ToolsState::NotInjected,
            tools_reason: None,
        };
        let runs = installed.agent().clone();
        let agent = (self.records).managed(runs, agent, record.rule, record.prompt);
        Ok((agent, installed, draining, legacy_relay))
    }

    /// Takes what the run that `agent` has installed now reports, until nothing reports of it any
    /// more. `draining` says that its exit is saved, and its last output is still to be read.
    pub(crate) fn follow_run(self: &Arc<Self>, agent: AgentHandle, events: Events, draining: bool) {
        let ending = draining
            .then(|| self.records.lifecycle().begin(Work::ExitCommit))
            .flatten();
        tokio::spawn(take_events(Arc::downgrade(self), agent, events, ending));
    }

    /// Looks up session names as agents take turns (DAPI-17).
    pub(crate) fn follow_session_names(self: &Arc<Self>) {
        tokio::spawn(learn_session_names(self.clone(), self.records.subscribe()));
    }

    /// Saves the session that the CLI reports in `agent`'s run `run`, then learns its name.
    async fn save_session(
        self: Arc<Self>,
        agent: AgentHandle,
        run: RunId,
        session: Option<String>,
        receipt: Receipt,
    ) {
        gate_for_test("before-session-commit");
        let (store, id, saving) = (
            self.records.store().clone(),
            agent.id().to_owned(),
            session.clone(),
        );
        if let Err(error) =
            api::blocking(move || store.record_session(&id, saving.as_deref())).await
        {
            log(
                "warn",
                &format!(
                    "could not save the session of {}: {}",
                    agent.id(),
                    error.message
                ),
            );
            return;
        }
        receipt.sign();
        if let Some(session) = session {
            let read = SessionNameRead::Captured(session);
            self.learn_name_in_run(agent, run, read).await;
        }
    }

    /// Learns the name of the session, unless another run than `run` is installed by now.
    async fn learn_name_in_run(
        self: Arc<Self>,
        agent: AgentHandle,
        run: RunId,
        read: SessionNameRead,
    ) {
        if agent.run() == Some(run) {
            self.learn_session_name(&agent, read).await;
        }
    }

    /// An older Keeper acknowledges its stop on the link only: that evidence is saved, before the
    /// run's exit can be.
    fn save_creator_stop(&self, id: &str, process: &ProcessIdentity) {
        if let Err(error) =
            blocking_in_place(|| self.records.store().record_creator_stop(id, process))
        {
            log("warn", &format!("{error:#}"));
        }
    }

    /// Saves how `agent`'s run ended, with the notice its creator gets, retrying until the store
    /// takes it. The run is held until then.
    async fn save_exit(self: Arc<Self>, agent: AgentHandle, end: RunEnd, receipt: Receipt) {
        pause_for_test("before-exit-commit");
        let ending = self.bus.ending(&agent, &end);
        let mut delay = EXIT_RETRY;
        while let Err(error) = self.bus.save_ending(&ending).await {
            self.records.lifecycle().delay_exit(&format!(
                "could not save the exit of {}: {}",
                agent.id(),
                error.message
            ));
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(LONGEST_EXIT_RETRY);
        }
        self.records.lifecycle().clear_exit_delay();
        receipt.sign();
    }

    /// Gives unused database storage back once every run is let go.
    async fn release_store_cache(&self) {
        if self.runtime.busy().is_none() {
            let store = self.records.store().clone();
            if let Err(error) = api::blocking(move || store.release_cache()).await {
                log("warn", &error.message);
            }
        }
    }

    /// Saves and publishes the CLI's native name for this session (DAPI-17).
    async fn learn_session_name(self: &Arc<Self>, agent: &AgentHandle, read: SessionNameRead) {
        if cli_if_valid(agent.rule()).is_none() {
            return;
        }
        let only_missing = !matches!(read, SessionNameRead::Refresh);
        let mut info = agent.info();
        if let SessionNameRead::Captured(session) = read {
            info.session = Some(session);
        }
        let Some(session) = info.session.as_deref() else {
            return;
        };
        let launch = blocking_in_place(|| self.records.store().launch_details(agent.id()))
            .unwrap_or_default();
        if only_missing && launch.session_name.is_some() {
            return;
        }
        let Some(saved) = self
            .native_session(agent, &info, &ResumeLogin::new(), launch.options.as_ref())
            .await
        else {
            return;
        };
        let (store, id, session) = (
            self.records.store().clone(),
            agent.id().to_owned(),
            session.to_owned(),
        );
        match api::blocking(move || {
            store.record_session_name(&id, &session, saved.title.as_deref(), only_missing)
        })
        .await
        {
            Ok(true) => agent.publish(),
            Ok(false) => {}
            Err(error) => log(
                "warn",
                &format!(
                    "could not save the session name of {}: {}",
                    agent.id(),
                    error.message
                ),
            ),
        }
    }

    pub(super) async fn native_session(
        &self,
        agent: &AgentHandle,
        info: &ManagedAgent,
        login: &ResumeLogin,
        launch: Option<&entries::LaunchOptions>,
    ) -> Option<SavedSession> {
        info.session.as_ref()?;
        let settings = launch::read_settings().ok();
        let configured = settings
            .as_ref()
            .map(|settings| entries::read(catalog(), settings))
            .unwrap_or_default();
        let entry = entries::find(&configured, &info.cli);
        let args = launch
            .map(|options| options.args.clone())
            .or_else(|| {
                entry
                    .and_then(|entry| entry.launch_options(None, None, &[]).ok())
                    .map(|options| options.args)
            })
            .unwrap_or_default();
        let environment = if info.process == ProcessState::Running {
            let runs = agent.runs().ok()?;
            blocking_in_place(|| runs.environment()).ok().flatten()?
        } else {
            let (login, _) = self.resume_login(login).await.ok()?;
            match entry {
                Some(entry) => entry.environment(login),
                None => login.clone(),
            }
        };
        let (agent, info) = (agent.clone(), info.clone());
        tokio::task::spawn_blocking(move || saved_session(&agent, &info, &environment, &args))
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
    }

    pub(super) async fn resume_login<'a>(
        &self,
        login: &'a ResumeLogin,
    ) -> Result<&'a LoginEnvironment, ErrorBody> {
        login
            .get_or_init(|| self.launch_context(None, BTreeMap::new()))
            .await
            .as_ref()
            .map_err(Clone::clone)
    }
}

/// Takes the events of a run of `agent` in order. The daemon stays while `ending`, from the run's
/// exit until its last output was read.
async fn take_events(
    control: Weak<Control>,
    agent: AgentHandle,
    mut events: Events,
    mut ending: Option<WorkGuard>,
) {
    let run = events.run();
    let mut ended = false;
    while let Some(event) = events.recv().await {
        let Some(control) = control.upgrade() else {
            return;
        };
        match event {
            Event::StatusChanged => agent.publish(),
            Event::SessionChanged { session, receipt } => {
                tokio::spawn(control.save_session(agent.clone(), run, session, receipt));
            }
            Event::SessionConfirmed => {
                let read = SessionNameRead::Refresh;
                tokio::spawn(control.learn_name_in_run(agent.clone(), run, read));
            }
            Event::CreatorStopAccepted(process) => control.save_creator_stop(agent.id(), &process),
            Event::Exited { end, receipt } => {
                ended = true;
                ending = control.records.lifecycle().begin(Work::ExitCommit);
                agent.keep_end(run);
                tokio::spawn(control.save_exit(agent.clone(), end, receipt));
            }
            Event::Drained => {
                if ended {
                    // DAPI-17: the agent's end is the last moment its session name is read.
                    let (control, agent) = (control.clone(), agent.clone());
                    tokio::spawn(async move {
                        let last = SessionNameRead::Refresh;
                        control.learn_session_name(&agent, last).await;
                    });
                }
                control.release_store_cache().await;
                ending = None;
            }
        }
    }
    drop(ending);
}

/// Reads the exact recorded session of `agent` using the supplied launch choices. Blocking.
fn saved_session(
    agent: &AgentHandle,
    info: &ManagedAgent,
    environment: &BTreeMap<String, String>,
    args: &[String],
) -> Result<Option<SavedSession>, ErrorBody> {
    let Some(id) = info.session.as_deref() else {
        return Ok(None);
    };
    let folder = Path::new(&info.cwd);
    agent.runs()?.saved_session(id, folder, environment, args)
}

/// DAPI-17: Refreshes the name at turn end and fills a missing name on the first submission or
/// on entering Error. The name's own publication does not trigger another read.
async fn learn_session_names(
    control: Arc<Control>,
    mut changes: broadcast::Receiver<AgentsUpdate>,
) {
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
                if let Some(agent) = control.records.agent(&agent.agent_id) {
                    let control = control.clone();
                    tokio::spawn(async move { control.learn_session_name(&agent, read).await });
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

#[cfg(test)]
mod tests {
    use facade_base::model::message::{DeliveryFailure, DeliveryStatus, FACADE, Message};
    use facade_base::terminal::TestCli;
    use facade_base::test_support::TestFolder;
    use facade_kernel::runtime::test_support::{lose_actor, report_exit};
    use tokio::sync::oneshot;
    use tokio::time::{Instant, timeout};

    use super::*;
    use crate::bus::Change;
    use crate::test_support::{FIVE_SECONDS, control, exit_with, message, pixel, run_over};

    /// Whether the store holds an exit of `agent`: it takes only the first one.
    fn exit_is_saved(control: &Control, agent: &AgentHandle) -> bool {
        let another = control
            .records
            .store()
            .record_exit(agent.id(), &exit_with(99), None);
        !another.unwrap().0
    }

    /// Waits until the CLI has read `wanted`, on a thread, as the read blocks.
    async fn cli_reads(cli: &TestCli, wanted: &'static [u8]) {
        let mut side = cli.try_clone().unwrap();
        let (told, read) = oneshot::channel();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            while !bytes.ends_with(wanted) {
                let mut byte = [0];
                match side.read_input(&mut byte) {
                    Ok(1..) => bytes.push(byte[0]),
                    _ => return,
                }
            }
            let _ = told.send(());
        });
        timeout(FIVE_SECONDS, read)
            .await
            .expect("the CLI reads the input in time")
            .expect("the terminal stays open");
    }

    /// An exit the store refuses holds the run until the store takes it. It is then saved once,
    /// with one notice to the creator.
    #[tokio::test]
    async fn a_run_is_held_until_the_store_takes_its_exit() {
        let folder = TestFolder::new("exit-refused-by-store");
        let control = control(&folder).await;
        let (agent, _cli) = pixel(&control, Some("a2"), false).await;

        control.records.store().set_read_only(true);
        report_exit(&control.runtime, "a1", exit_with(23));
        // Longer than the output drains and than the first wait before another try.
        let refused = EXIT_RETRY * 5 / 2;
        let over = timeout(refused, agent.runs().unwrap().wait_drained()).await;
        assert!(over.is_err(), "the run was let go of with its exit unsaved");
        assert_eq!(agent.exit(), Some(exit_with(23)));
        assert!(control.bus.messages().inbox("a2").is_empty());

        control.records.store().set_read_only(false);
        let drained = run_over(&agent).await;
        assert!(exit_is_saved(&control, &agent));
        let notices = control.bus.messages().inbox("a2");
        let [notice] = notices.as_slice() else {
            panic!("the exit is saved with one notice: {notices:?}");
        };
        assert_eq!(notice.from, FACADE);
        assert!(notice.text.contains("with exit code 23"), "{}", notice.text);
        drained.remove().await;
    }

    /// A message whose paste has begun, and which nothing confirmed, gets its result before the
    /// exit that cut it off is saved.
    #[tokio::test]
    async fn a_message_cut_off_by_an_exit_is_settled_before_the_exit_is_saved() {
        let folder = TestFolder::new("exit-after-settlement");
        let control = control(&folder).await;
        let (agent, mut cli) = pixel(&control, Some("a2"), false).await;
        // The CLI reports that it has started: a message no longer waits for that (MSG-28).
        cli.write_output(b"\x1b]7501;state=idle\x07").unwrap();
        let sent = Message {
            from: "a2".into(),
            ..message(0, "a1")
        };
        let (sent, _settled) = control.bus.messages().post_new(sent);
        let due = Instant::now() + Duration::from_secs(30);
        assert!(control.bus.hand_to_typist(&agent, &sent, due, false).await);
        cli_reads(&cli, "\x1b[200~📨\x1b[201~".as_bytes()).await;
        let pending = control
            .records
            .store()
            .message_table()
            .pending_messages()
            .unwrap();
        let [pasted] = pending.as_slice() else {
            panic!("one message is pending");
        };
        assert_eq!(pasted.message.message_id, sent.message_id);
        assert!(pasted.paste.is_some(), "the paste is recorded");

        // The notice to the creator is committed with the exit.
        let mut changes = control.bus.messages().subscribe();
        report_exit(&control.runtime, "a1", exit_with(0));
        let mut result = None;
        let notice = timeout(FIVE_SECONDS, async {
            loop {
                match changes.recv().await.unwrap() {
                    Change::Updated(message) if message.to == "a2" => break message,
                    Change::Updated(message) => result = Some(message.delivery),
                    Change::Removed { .. } => {}
                }
            }
        })
        .await
        .expect("the exit is saved");
        assert_eq!(notice.from, FACADE);
        let result = result.expect("the message has its result before the exit is saved");
        assert_eq!(
            (result.status, result.reason),
            (DeliveryStatus::Failure, Some(DeliveryFailure::Ended))
        );
        let drained = run_over(&agent).await;
        assert!(exit_is_saved(&control, &agent));
        drained.remove().await;
    }

    /// What runs an agent can stop by itself while the CLI runs on. The exit that follows is
    /// saved all the same, with the notice the creator gets of it.
    #[tokio::test]
    async fn msg_25_life_31_an_exit_after_the_actor_stopped_by_itself_reaches_the_creator() {
        let folder = TestFolder::new("exit-without-actor");
        let control = control(&folder).await;
        let (agent, _cli) = pixel(&control, Some("a2"), false).await;
        lose_actor(agent.runs().unwrap()).await;
        assert_eq!(agent.info().process, ProcessState::Running);

        report_exit(&control.runtime, "a1", exit_with(0));
        let drained = run_over(&agent).await;
        assert!(exit_is_saved(&control, &agent));
        let notices = control.bus.messages().inbox("a2");
        let [notice] = notices.as_slice() else {
            panic!("the exit is saved with one notice: {notices:?}");
        };
        assert!(
            notice.text.contains("ended with exit code 0"),
            "{}",
            notice.text
        );
        drained.remove().await;
    }
}
