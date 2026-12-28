//! The listed agents, and what their runs report.
//!
//! The daemon keeps an agent's record; what runs the agent keeps its status. [`AgentHandle`] joins
//! the two each time it is asked, and publishes them under the record's lock, so that publications
//! follow the state of an accepted stop (DAPI-19).
//!
//! Each installed run has one task that takes its events in order. What an event asks to be saved
//! is saved in a task of its own, so that changes go out meanwhile. The run waits for it: no resume
//! and no removal begins before the exit is saved.

use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use facade_base::model::agent::{
    AgentLabel, AgentsUpdate, HowEnded, ManagedAgent, ManagedAgentState, StateDetail, Stopper,
};
use facade_base::model::error::ErrorBody;
use facade_base::process::{ProcessExit, ProcessIdentity, ProcessState};
use facade_base::task::blocking_in_place;
use facade_base::test_points::{gate_for_test, pause_for_test};
use facade_kernel::runtime::{
    Agent, Event, Events, Incident, Receipt, Refusal, RunEnd, RunId, Status, ToolsConnection,
    ToolsStage,
};
use tokio::sync::{broadcast, watch};

use crate::bus::messages::Due;
use crate::control::resume::SessionNameRead;
use crate::records::lifecycle::{Work, WorkGuard};
use crate::{Daemon, blocking, log};

/// The wait before an exit that could not be saved is saved again, doubled each time up to the
/// longest.
const EXIT_RETRY: Duration = Duration::from_millis(500);
const LONGEST_EXIT_RETRY: Duration = Duration::from_secs(30);

/// One listed agent. A copy is the same agent.
#[derive(Clone)]
pub(crate) struct AgentHandle(Arc<Listed>);

struct Listed {
    id: String,
    /// The name of the CLI rule the agent was started by.
    rule: Option<String>,
    /// What runs the agent. None for a guest, a session the person started in a terminal that is
    /// not Facade Framework's.
    runs: Option<Agent>,
    /// The prompt the agent was started with, and the run that was started with it.
    start_prompt: Option<(RunId, u64)>,
    /// The status is read while this is held.
    record: Mutex<Record>,
    /// What the runs need someone for.
    incident: watch::Sender<Incident>,
    /// Serializes adoption, stop, removal and resume.
    run_change: Arc<tokio::sync::Mutex<()>>,
}

struct Record {
    /// What the daemon keeps. Of an agent it runs, the process, the size, the session and the state
    /// come from the status.
    agent: ManagedAgent,
    stop: Option<Arc<StopTicket>>,
    /// The agent is off the list: nothing is published of it any more.
    removed: bool,
}

impl Record {
    fn info(&self, status: Option<&Status>) -> ManagedAgent {
        let agent = self.agent.clone();
        let Some(status) = status.cloned() else {
            return agent;
        };
        ManagedAgent {
            pid: status.pid,
            process: status.process,
            exit: status.exit,
            cols: status.cols,
            rows: status.rows,
            session: status.session,
            state: status.state,
            state_detail: status.state_detail,
            said: status.said,
            tools_state: status.tools_state,
            tools_reason: status.tools_reason,
            ..agent
        }
    }

    /// The accepted stop of the installed run, while that goes on and the stop has not settled.
    fn pending_stop(&self, status: Option<&Status>) -> Option<&Arc<StopTicket>> {
        let status = status.filter(|status| status.process == ProcessState::Running)?;
        (self.stop.as_ref()).filter(|stop| stop.run == status.run && stop.pending())
    }

    /// DAPI-13: the record the `agents` topic gives, and `agent.inspect` gives the Shell and MCP: a
    /// run whose stop was accepted shows as ended by that stop until it settles.
    fn published(&self, status: Option<&Status>) -> ManagedAgent {
        let mut info = self.info(status);
        if let Some(stop) = self.pending_stop(status) {
            ended_by_stop(&mut info, stop.stopper.clone());
        }
        info
    }
}

/// DAPI-13: shows `info` as ended by an accepted stop, asked for by `stopper` (LIFE-15). Its exit
/// follows when the CLI has exited.
fn ended_by_stop(info: &mut ManagedAgent, stopper: Option<Stopper>) {
    info.process = ProcessState::Ended;
    info.state = ManagedAgentState::Ended;
    info.state_detail = Some(StateDetail {
        how: Some(HowEnded::Stopped),
        stopped_by: stopper,
        ..Default::default()
    });
}

/// What everyone who waits for a stop is told.
pub(crate) type StopAnswer = Result<StoppedRun, ErrorBody>;

#[derive(Clone, Debug)]
pub(crate) struct StoppedRun {
    pub(crate) exit: ProcessExit,
    // A caller removing the agent needs the exit even if the address cannot be projected.
    pub(crate) label: Result<AgentLabel, ErrorBody>,
}

/// An accepted stop of one run, shared by everyone who waits for it (LIFE-12).
pub(crate) struct StopTicket {
    pub(crate) run: RunId,
    /// LIFE-15: who asked for the stop, for the run's state.
    pub(crate) stopper: Option<Stopper>,
    /// LIFE-10: the run takes no input until the stop settles.
    refusal: Mutex<Option<Refusal>>,
    /// The record of the run as it ended before the stop was carried out: another run can be
    /// installed by then.
    ended: OnceLock<ManagedAgent>,
    reply: watch::Sender<Option<StopAnswer>>,
}

impl StopTicket {
    pub(crate) fn pending(&self) -> bool {
        self.reply.borrow().is_none()
    }

    pub(crate) fn answer(&self) -> Option<StopAnswer> {
        self.reply.borrow().clone()
    }

    pub(crate) fn settle(&self, answer: StopAnswer) {
        self.reply.send_replace(Some(answer));
        *self.refusal.lock().unwrap() = None;
    }

    pub(crate) async fn wait(&self) -> StopAnswer {
        let mut reply = self.reply.subscribe();
        reply
            .wait_for(Option::is_some)
            .await
            .expect("the stop ticket holds its sender")
            .as_ref()
            .expect("the stop has settled")
            .clone()
    }
}

impl AgentHandle {
    /// An agent that `runs` runs, started by the CLI rule named `rule` and, where its installed run
    /// was started with a prompt, with message `start_prompt`.
    pub(crate) fn new(
        runs: Agent,
        agent: ManagedAgent,
        rule: Option<String>,
        start_prompt: Option<u64>,
    ) -> AgentHandle {
        let start_prompt = start_prompt.map(|number| (runs.input_run(), number));
        Self::of(Some(runs), agent, rule, start_prompt)
    }

    /// A guest. Nothing of Facade Framework's runs it: what is asked of its terminal is refused.
    pub(crate) fn guest(agent: ManagedAgent) -> AgentHandle {
        Self::of(None, agent, None, None)
    }

    /// Records used by tests that project agent state without starting actors or CLIs.
    #[cfg(test)]
    pub(crate) fn for_record(agent: ManagedAgent, rule: String) -> AgentHandle {
        Self::of(None, agent, Some(rule), None)
    }

    fn of(
        runs: Option<Agent>,
        agent: ManagedAgent,
        rule: Option<String>,
        start_prompt: Option<(RunId, u64)>,
    ) -> AgentHandle {
        let incident = runs
            .as_ref()
            .map_or_else(Incident::default, |runs| runs.status().incident);
        AgentHandle(Arc::new(Listed {
            id: agent.agent_id.clone(),
            rule,
            runs,
            start_prompt,
            record: Mutex::new(Record {
                agent,
                stop: None,
                removed: false,
            }),
            incident: watch::channel(incident).0,
            run_change: Arc::default(),
        }))
    }

    pub(crate) fn id(&self) -> &str {
        &self.0.id
    }

    /// The name of the CLI rule the agent was started by.
    pub(crate) fn rule(&self) -> Option<&str> {
        self.0.rule.as_deref()
    }

    /// What runs the agent. A guest answers as an agent does whose actor stopped.
    pub(crate) fn runs(&self) -> Result<&Agent, ErrorBody> {
        let runs = self.0.runs.as_ref();
        runs.ok_or_else(|| ErrorBody::agent_unavailable(self.id()))
    }

    /// Whether nothing answers for the agent: it is a guest, or what runs it stopped by itself.
    pub(crate) fn is_unavailable(&self) -> bool {
        self.0.runs.as_ref().is_none_or(Agent::is_unavailable)
    }

    /// Reads the record and the status at one moment.
    fn read<T>(&self, read: impl FnOnce(&Record, Option<&Status>) -> T) -> T {
        let record = self.0.record.lock().unwrap();
        let status = self.0.runs.as_ref().map(Agent::status);
        read(&record, status.as_ref())
    }

    /// The agent's record now.
    pub(crate) fn info(&self) -> ManagedAgent {
        self.read(Record::info)
    }

    /// The agent's record as it was at `status`.
    pub(crate) fn info_at(&self, status: &Status) -> ManagedAgent {
        self.0.record.lock().unwrap().info(Some(status))
    }

    /// The record as the `agents` topic gives it (DAPI-13).
    pub(crate) fn published(&self) -> ManagedAgent {
        self.read(Record::published)
    }

    /// The installed run, which a guest has none of, and the record with it.
    pub(crate) fn installed_record(&self) -> (Option<RunId>, ManagedAgent) {
        self.read(|record, status| (status.map(|status| status.run), record.info(status)))
    }

    /// The record, and whether an accepted stop of its run has not settled.
    pub(crate) fn stop_projection(&self) -> (ManagedAgent, bool) {
        self.read(|record, status| (record.info(status), record.pending_stop(status).is_some()))
    }

    /// The accepted stop of run `run` while it has not settled.
    pub(crate) fn pending_stop(&self, run: Option<RunId>) -> Option<Arc<StopTicket>> {
        self.read(|record, status| {
            let stop = record.pending_stop(status);
            stop.filter(|stop| Some(stop.run) == run).cloned()
        })
    }

    /// The record with the number of the incident it shows.
    pub(crate) fn prompt_result_facts(&self) -> (ManagedAgent, u64) {
        self.read(|record, status| {
            let incident = status.map_or_else(Incident::default, |status| status.incident);
            (record.info(status), incident.number)
        })
    }

    /// The full title supplied by the terminal, for the caller to project.
    pub(crate) fn title(&self) -> Option<String> {
        self.read(|_, status| status?.title.clone())
    }

    /// The exit of the installed run, once it ended.
    pub(crate) fn exit(&self) -> Option<ProcessExit> {
        self.read(|_, status| status?.exit.clone())
    }

    pub(crate) fn is_guest(&self) -> bool {
        self.0.record.lock().unwrap().agent.guest
    }

    /// The run that input sent now is for. A guest has none.
    pub(crate) fn run(&self) -> Option<RunId> {
        self.0.runs.as_ref().map(Agent::input_run)
    }

    /// The prompt the installed run could still owe, if it was the original start.
    pub(crate) fn start_prompt(&self) -> Option<u64> {
        let (run, number) = self.0.start_prompt?;
        (self.run() == Some(run)).then_some(number)
    }

    /// What the agent's runs need someone for, as it changes. It ends with the agent.
    pub(crate) fn incidents(&self) -> watch::Receiver<Incident> {
        self.0.incident.subscribe()
    }

    /// Waits until run `run` has ended or another takes its place. A guest has no run to wait for.
    pub(crate) async fn wait_for_exit(&self, run: RunId) {
        if let Some(runs) = &self.0.runs {
            runs.wait_for_exit(run).await;
        }
    }

    /// Counts a verified connection of run `run`'s tools until it is dropped. None where the run is
    /// not running.
    #[must_use = "the connection counts until this is dropped"]
    pub(crate) fn hold_tools_connection(
        &self,
        run: RunId,
        stage: ToolsStage,
    ) -> Option<ToolsConnection> {
        self.0.runs.as_ref()?.hold_tools_connection(run, stage)
    }

    /// Waits for the lock that serializes adoption, stop, removal and resume.
    pub(crate) async fn lock_run_change(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.0.run_change.clone().lock_owned().await
    }

    /// Tells the `agents` topic the record as it gives it now (DAPI-13, DAPI-19), and whoever
    /// follows the agent's incidents.
    pub(crate) fn publish(&self, changes: &broadcast::Sender<AgentsUpdate>) {
        self.publish_record(&self.0.record.lock().unwrap(), changes);
    }

    fn publish_record(&self, record: &Record, changes: &broadcast::Sender<AgentsUpdate>) {
        if record.removed {
            return;
        }
        let status = self.0.runs.as_ref().map(Agent::mark_status_shown);
        if let Some(status) = &status {
            self.0.incident.send_if_modified(|incident| {
                std::mem::replace(incident, status.incident) != status.incident
            });
        }
        let _ = changes.send(AgentsUpdate::Updated {
            agent: Box::new(record.published(status.as_ref())),
        });
    }

    /// The agent is off the list and its record deleted: tells the `agents` topic, which hears
    /// nothing of it after this.
    pub(crate) fn removed(&self, changes: &broadcast::Sender<AgentsUpdate>) {
        let mut record = self.0.record.lock().unwrap();
        record.removed = true;
        let _ = changes.send(AgentsUpdate::Removed {
            agent_id: self.0.id.clone(),
            machine_id: record.agent.machine_id.clone(),
        });
    }

    /// Records a committed name and tells the `agents` topic.
    pub(crate) fn rename(
        &self,
        name: String,
        changes: &broadcast::Sender<AgentsUpdate>,
    ) -> ManagedAgent {
        let mut record = self.0.record.lock().unwrap();
        record.agent.name = name;
        self.publish_record(&record, changes);
        let status = self.0.runs.as_ref().map(Agent::status);
        record.info(status.as_ref())
    }

    /// Records the committed YOLO setting for a resumed run.
    pub(crate) fn set_yolo(&self, yolo: bool) {
        self.0.record.lock().unwrap().agent.yolo = yolo;
    }

    /// A guest ended.
    pub(crate) fn mark_ended(&self) {
        self.0.record.lock().unwrap().agent.process = ProcessState::Ended;
    }

    /// LIFE-10, LIFE-12: Accept at most one queued stop for the installed, live run, asked for by
    /// `stopper` where known (LIFE-15). A new stop is published at once (DAPI-19).
    pub(crate) fn accept_stop(
        &self,
        stopper: Option<Stopper>,
        changes: &broadcast::Sender<AgentsUpdate>,
    ) -> Option<(Arc<StopTicket>, ManagedAgent, bool)> {
        let runs = self.0.runs.as_ref()?;
        let mut record = self.0.record.lock().unwrap();
        let status = runs.status();
        if status.process != ProcessState::Running || status.exit.is_some() {
            return None;
        }
        let info = record.info(Some(&status));
        if let Some(stop) = &record.stop
            && stop.run == status.run
        {
            return Some((stop.clone(), info, false));
        }
        // None where the run ended just now.
        let refusal = runs.refuse_input(status.run)?;
        let stop = Arc::new(StopTicket {
            run: status.run,
            stopper,
            refusal: Mutex::new(Some(refusal)),
            ended: OnceLock::new(),
            reply: watch::channel(None).0,
        });
        record.stop = Some(stop.clone());
        self.publish_record(&record, changes);
        Some((stop, info, true))
    }

    /// LIFE-12: Clears the settled stop. A run that it did not end shows as running again.
    pub(crate) fn finish_stop(
        &self,
        stop: &Arc<StopTicket>,
        changes: &broadcast::Sender<AgentsUpdate>,
    ) {
        let mut record = self.0.record.lock().unwrap();
        let current = record.stop.as_ref();
        if current.is_some_and(|current| Arc::ptr_eq(current, stop)) {
            record.stop = None;
            let runs = self.0.runs.as_ref();
            if runs.is_some_and(|runs| runs.status().process == ProcessState::Running) {
                self.publish_record(&record, changes);
            }
        }
    }

    /// The record of the run `stop` is for as it ended by itself, before the stop was carried out
    /// (DAPI-21).
    pub(crate) fn ended_before(&self, stop: &StopTicket) -> Option<ManagedAgent> {
        stop.ended.get().cloned().or_else(|| {
            let (run, info) = self.installed_record();
            (run == Some(stop.run) && info.exit.is_some()).then_some(info)
        })
    }

    /// DAPI-21: A queued stop of run `run`, which ended, keeps the run's final record through a
    /// subsequent resume.
    fn keep_end(&self, run: RunId) {
        self.read(|record, status| {
            if let (Some(stop), Some(status)) = (&record.stop, status)
                && stop.run == run
                && status.run == run
                && status.exit.is_some()
            {
                stop.ended.get_or_init(|| record.info(Some(status)));
            }
        });
    }
}

impl Daemon {
    /// Takes what the run that `agent` has installed now reports, until nothing reports of it any
    /// more. `draining` says that its exit is saved, and its last output is still to be read.
    pub(crate) fn follow_run(self: &Arc<Self>, agent: AgentHandle, events: Events, draining: bool) {
        let ending = draining
            .then(|| self.lifecycle.begin(Work::ExitCommit))
            .flatten();
        tokio::spawn(take_events(Arc::downgrade(self), agent, events, ending));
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
        let (store, id, saving) = (self.store.clone(), agent.id().to_owned(), session.clone());
        if let Err(error) = blocking(move || store.record_session(&id, saving.as_deref())).await {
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
        if let Err(error) = blocking_in_place(|| self.store.record_creator_stop(id, process)) {
            log("warn", &format!("{error:#}"));
        }
    }

    /// Saves how `agent`'s run ended, with the notice its creator gets, retrying until the store
    /// takes it. The run is held until then.
    async fn save_exit(self: Arc<Self>, agent: AgentHandle, end: RunEnd, receipt: Receipt) {
        pause_for_test("before-exit-commit");
        let notice = self.creator_end_notice(&agent, &end);
        let first_prompt = agent.start_prompt();
        let mut delay = EXIT_RETRY;
        let saved = loop {
            let due = Due::now();
            let local = notice
                .as_ref()
                .filter(|(creator, _)| creator.machine_id == self.machine_id)
                .map(|(creator, notice)| self.local_notice(creator, notice, &due));
            let result = match local.transpose() {
                Ok(local) => {
                    let (daemon, id, exit) =
                        (self.clone(), agent.id().to_owned(), end.exit.clone());
                    blocking(move || {
                        let (messages, store) = (&daemon.messages, &daemon.store);
                        messages.record_exit(store, &id, &exit, first_prompt, local, &due)
                    })
                    .await
                }
                Err(error) => Err(error),
            };
            match result {
                Ok(saved) => break saved,
                Err(error) => {
                    self.lifecycle.delay_exit(&format!(
                        "could not save the exit of {}: {}",
                        agent.id(),
                        error.message
                    ));
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(LONGEST_EXIT_RETRY);
                }
            }
        };
        if saved
            && let Some((creator, notice)) = notice
            && creator.machine_id != self.machine_id
        {
            self.route_notice(creator, notice);
        }
        self.lifecycle.clear_exit_delay();
        receipt.sign();
    }

    /// Gives unused database storage back once every run is let go.
    async fn release_store_cache(&self) {
        if self.runtime.busy().is_none() {
            let store = self.store.clone();
            if let Err(error) = blocking(move || store.release_cache()).await {
                log("warn", &error.message);
            }
        }
    }
}

/// Takes the events of a run of `agent` in order. The daemon stays while `ending`, from the run's
/// exit until its last output was read.
async fn take_events(
    daemon: Weak<Daemon>,
    agent: AgentHandle,
    mut events: Events,
    mut ending: Option<WorkGuard>,
) {
    let run = events.run();
    let mut ended = false;
    while let Some(event) = events.recv().await {
        let Some(daemon) = daemon.upgrade() else {
            return;
        };
        match event {
            Event::StatusChanged => agent.publish(&daemon.changes),
            Event::SessionChanged { session, receipt } => {
                tokio::spawn(daemon.save_session(agent.clone(), run, session, receipt));
            }
            Event::SessionConfirmed => {
                let read = SessionNameRead::Refresh;
                tokio::spawn(daemon.learn_name_in_run(agent.clone(), run, read));
            }
            Event::CreatorStopAccepted(process) => daemon.save_creator_stop(agent.id(), &process),
            Event::Exited { end, receipt } => {
                ended = true;
                ending = daemon.lifecycle.begin(Work::ExitCommit);
                agent.keep_end(run);
                tokio::spawn(daemon.save_exit(agent.clone(), end, receipt));
            }
            Event::Drained => {
                if ended {
                    // DAPI-17: the agent's end is the last moment its session name is read.
                    let (daemon, agent) = (daemon.clone(), agent.clone());
                    tokio::spawn(async move {
                        let last = SessionNameRead::Refresh;
                        daemon.learn_session_name(&agent, last).await;
                    });
                }
                daemon.release_store_cache().await;
                ending = None;
            }
        }
    }
    drop(ending);
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashSet;
    use std::path::Path;

    use facade_base::api_v1::daemon::ConnectedMachine;
    use facade_base::model::message::{DeliveryFailure, DeliveryStatus, FACADE, Message};
    use facade_base::terminal::{TestCli, test_terminal};
    use facade_base::test_support::TestFolder;
    use facade_kernel::runtime::DrainedRun;
    use facade_kernel::runtime::test_support::{lose_actor, report_exit, start_on, unconnected};
    use tokio::sync::{mpsc, oneshot};
    use tokio::time::{Instant, timeout};

    use super::*;
    use crate::bus::messages::Change;
    use crate::bus::messages::tests::{message, post_new};
    use crate::control::runs::RecoveryProgress;
    use crate::network::connections::Network;
    use crate::records::store::Store;

    pub(crate) const MACHINE: &str = "e0dc2812-46d1-4cf2-82d2-e4940b1ef844";
    pub(crate) const FIVE_SECONDS: Duration = Duration::from_secs(5);

    /// A daemon of the Facade home `folder` over an empty store that has recovered, with no keeper
    /// and no process started.
    pub(crate) async fn daemon(folder: &Path) -> Arc<Daemon> {
        // The kernel finds an agent's CLI among those a test installs here.
        crate::records::catalog::catalog();
        let machine = ConnectedMachine {
            machine_id: MACHINE.into(),
            boot_id: facade_base::system::random_uuid(),
            name: "keeper-fixture".into(),
            build: facade_base::build::id(),
            ssh_cleans_processes: None,
        };
        let program = folder.join("facade-fixture");
        std::fs::write(&program, []).unwrap();
        let held = Arc::new(facade_base::test_support::hold_programs(&program, "fixture").unwrap());
        let framework = folder.join("framework");
        std::fs::create_dir_all(&framework).unwrap();
        let (daemon, recovery) = Daemon::new(
            &framework,
            Store::in_memory(),
            MACHINE.into(),
            Network::new(machine, None, mpsc::unbounded_channel().0),
            unconnected(folder, held),
            |_, _, _, _| unreachable!("no test removes a machine"),
        );
        let progress = RecoveryProgress::start();
        let unreadable = HashSet::new();
        let recovering = daemon.recover(recovery, Vec::new(), &unreadable, &progress);
        let (recovered, _reports) = recovering.await.unwrap();
        assert!(recovered.is_empty());
        Arc::new(daemon)
    }

    /// Agent #a1 Pixel, a Claude Code at its empty input, saved, listed and followed, with the
    /// CLI's end of its terminal. `creator` started it, and has a record of its own. `tools` says
    /// whether the CLI was given Facade Framework's tools.
    pub(crate) async fn pixel(
        daemon: &Arc<Daemon>,
        creator: Option<&str>,
        tools: bool,
    ) -> (AgentHandle, TestCli) {
        if let Some(creator) = creator {
            let record = crate::records::store::tests::record(creator);
            daemon.store.insert(&record).unwrap();
        }
        let mut record = crate::records::store::tests::record("a1");
        record.creator = creator.map(str::to_owned);
        daemon.store.insert(&record).unwrap();

        let (master, mut cli) = test_terminal(80, 24).unwrap();
        let border = "─".repeat(80);
        let input = format!("\x1b[?2004h\x1b[2J\x1b[H{border}\r\n❯\u{a0}\r\n{border}\x1b[2;3H");
        cli.write_output(input.as_bytes()).unwrap();
        let started = start_on(&daemon.runtime, "a1", "claude", tools, master);
        let installed = started.install().await.unwrap();
        let info = crate::network::lookup::tests::agent("a1", "Pixel", creator, "a1", true);
        let runs = installed.agent().clone();
        let agent = AgentHandle::new(runs, info, Some("claude".into()), None);
        let listed = agent.clone();
        daemon.agents.lock().unwrap().insert("a1".into(), listed);
        daemon.follow_run(agent.clone(), installed.mark_listed(), false);
        (agent, cli)
    }

    pub(crate) fn exit_with(code: i32) -> ProcessExit {
        ProcessExit {
            code: Some(code),
            signal: None,
            reason: None,
            at: "2026-11-10T00:00:00.000Z".into(),
        }
    }

    /// Waits until nothing is left of `agent`'s ended run.
    pub(crate) async fn run_over(agent: &AgentHandle) -> DrainedRun<'_> {
        timeout(FIVE_SECONDS, agent.runs().unwrap().wait_drained())
            .await
            .expect("the ended run is let go of")
            .unwrap()
    }

    /// Whether the store holds an exit of `agent`: it takes only the first one.
    fn exit_is_saved(daemon: &Daemon, agent: &AgentHandle) -> bool {
        let another = daemon.store.record_exit(agent.id(), &exit_with(99), None);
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
        let daemon = daemon(&folder).await;
        let (agent, _cli) = pixel(&daemon, Some("a2"), false).await;

        daemon.store.set_read_only(true);
        report_exit(&daemon.runtime, "a1", exit_with(23));
        // Longer than the output drains and than the first wait before another try.
        let refused = EXIT_RETRY * 5 / 2;
        let over = timeout(refused, agent.runs().unwrap().wait_drained()).await;
        assert!(over.is_err(), "the run was let go of with its exit unsaved");
        assert_eq!(agent.exit(), Some(exit_with(23)));
        assert!(daemon.messages.inbox("a2").is_empty());

        daemon.store.set_read_only(false);
        let drained = run_over(&agent).await;
        assert!(exit_is_saved(&daemon, &agent));
        let notices = daemon.messages.inbox("a2");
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
        let daemon = daemon(&folder).await;
        let (agent, mut cli) = pixel(&daemon, Some("a2"), false).await;
        // The CLI reports that it has started: a message no longer waits for that (MSG-28).
        cli.write_output(b"\x1b]7501;state=idle\x07").unwrap();
        let sent = Message {
            from: "a2".into(),
            ..message(0, "a1")
        };
        let (sent, _settled) = post_new(&daemon.messages, sent);
        let due = Instant::now() + Duration::from_secs(30);
        assert!(daemon.hand_to_typist(&agent, &sent, due, false).await);
        cli_reads(&cli, "\x1b[200~📨\x1b[201~".as_bytes()).await;
        let pending = daemon.store.message_table().pending_messages().unwrap();
        let [pasted] = pending.as_slice() else {
            panic!("one message is pending");
        };
        assert_eq!(pasted.message.message_id, sent.message_id);
        assert!(pasted.paste.is_some(), "the paste is recorded");

        // The notice to the creator is committed with the exit.
        let mut changes = daemon.messages.subscribe();
        report_exit(&daemon.runtime, "a1", exit_with(0));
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
        assert!(exit_is_saved(&daemon, &agent));
        drained.remove().await;
    }

    /// What runs an agent can stop by itself while the CLI runs on. The exit that follows is
    /// saved all the same, with the notice the creator gets of it.
    #[tokio::test]
    async fn msg_25_life_31_an_exit_after_the_actor_stopped_by_itself_reaches_the_creator() {
        let folder = TestFolder::new("exit-without-actor");
        let daemon = daemon(&folder).await;
        let (agent, _cli) = pixel(&daemon, Some("a2"), false).await;
        lose_actor(agent.runs().unwrap()).await;
        assert_eq!(agent.info().process, ProcessState::Running);

        report_exit(&daemon.runtime, "a1", exit_with(0));
        let drained = run_over(&agent).await;
        assert!(exit_is_saved(&daemon, &agent));
        let notices = daemon.messages.inbox("a2");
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
