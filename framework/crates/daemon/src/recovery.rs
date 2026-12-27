//! Startup recovery: before any client is served, every agent the store keeps comes back, and the
//! messages the daemon before this one left pending are taken up again.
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
//! MSG-41. Settle a running agent's unfinished pastes before queuing messages that have not
//! started, in their original order and with their remaining budgets. Each agent has its own
//! task so serving does not wait for room in an input.
//!
//! Runs takes back each terminal the keeper holds (`take_back`), registers the recovered runs
//! (`register_recovered`) and stops or holds the ones no readable record owns
//! (`take_keeper_only`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use facade_base::api_v1::keeper::HeldAgent;
use facade_base::process::{EndReason, ProcessExit, ProcessIdentity, ProcessState};
use facade_base::terminal::PtyMaster;
use facade_base::{
    model::agent::{AgentRef, ManagedAgent, ManagedAgentState, Stopper, ToolsState},
    model::message::Message,
};
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::lifecycle::Work;
use crate::messages::{self, OwedResult, PromptWatch, Recipient, Settled, TakeUp};
use crate::operations::exit_sink;
use crate::store::{AgentRecord, KeptMessage};
use crate::{Daemon, blocking_in_place};
use facade_kernel::runtime::agent::ledger::Outcome;
use facade_kernel::runtime::agent::{
    self, ActorStart, AgentHandle, MessageTyping, ScreenStart, StateStart,
};

/// How many agents recover at once: bounds the keeper's requests and the memory screen replays
/// take.
const MAX_RECOVERIES_IN_FLIGHT: usize = 16;

fn log(level: &str, message: &str) {
    facade_base::log::write("daemon", level, message);
}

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
}

/// What is left to do for a recovered agent once it is listed.
enum Then {
    Nothing,
    /// Its exit was found now: save it.
    SaveExit(ProcessExit),
    /// Its saved exit stands: release its run once its output is drained.
    ReleaseWhenSettled,
}

/// One agent back from recovery, not listed yet.
struct Recovered {
    handle: AgentHandle,
    then: Then,
    follows_session: bool,
}

/// A message delivered again, with the receiver of its settlement.
type Delivering = (Message, watch::Receiver<Option<Settled>>);

/// Deadline, message with its settlement, and whether it is the first prompt.
type TypistWork = Vec<(Instant, Delivering, bool)>;

impl Daemon {
    /// Recovers and lists every readable agent. Registers every run the keeper holds, those of
    /// unreadable records too, and stops the rest; deletes screen and run folders without records.
    /// Fails where a terminal cannot be taken back from the keeper.
    pub(crate) async fn recover(
        self: &Arc<Self>,
        held: Vec<HeldAgent>,
        records: Vec<AgentRecord>,
        agent_ids: &HashSet<String>,
        progress: &RecoveryProgress,
    ) -> anyhow::Result<Vec<(ProcessExit, AgentHandle)>> {
        let mut held: HashMap<String, HeldAgent> = held
            .into_iter()
            .map(|run| (run.agent_id.clone(), run))
            .collect();
        let slots = Arc::new(Semaphore::new(MAX_RECOVERIES_IN_FLIGHT));
        let mut recoveries = JoinSet::new();
        for record in records {
            let run = held.remove(&record.agent_id);
            let (daemon, slots, steps) = (self.clone(), slots.clone(), progress.steps.clone());
            recoveries.spawn(async move {
                let _slot = slots.acquire_owned().await?;
                daemon.recover_agent(record, run, steps).await
            });
        }
        // What is left has no readable record: unreadable ones are held, the rest stopped.
        for (id, run) in held {
            let unreadable = self.records.is_unreadable(&id);
            self.runs
                .take_keeper_only(
                    run,
                    if unreadable {
                        facade_kernel::runtime::runs::KeeperOnly::Unreadable
                    } else {
                        facade_kernel::runtime::runs::KeeperOnly::NoRecord
                    },
                )
                .await
                .map_err(|error| {
                    anyhow::anyhow!("could not take back a run from the keeper: {error}")
                })?;
            progress.advance();
        }
        // Unreadable records count as records here: their folders stay.
        blocking_in_place(|| {
            self.screens.delete_without_records(agent_ids);
            self.runs.delete_folders_without_records(agent_ids);
        });
        let mut recovered = Vec::new();
        while let Some(agent) = recoveries.join_next().await {
            recovered.push(agent??);
        }
        Ok(self.list_recovered(recovered))
    }

    /// Lists the recovered agents at once, then starts what each still needs.
    fn list_recovered(
        self: &Arc<Self>,
        recovered: Vec<Recovered>,
    ) -> Vec<(ProcessExit, AgentHandle)> {
        {
            let mut agents = self.agents.lock().unwrap();
            for agent in &recovered {
                agents.insert(agent.handle.id().to_owned(), agent.handle.clone());
            }
        }
        let mut exits = Vec::new();
        for Recovered {
            handle,
            then,
            follows_session,
        } in recovered
        {
            let id = handle.id().to_owned();
            if follows_session {
                // Recovery read the session file before serving: the next read follows output.
                let committed = handle.info().session;
                self.runs.follow_session(
                    &id,
                    agent::FIRST_RUN,
                    committed,
                    handle.output_seen(),
                    facade_kernel::runtime::runs::FirstRead::AfterOutput,
                );
            }
            match then {
                Then::Nothing => {}
                Then::SaveExit(exit) => exits.push((exit, handle)),
                Then::ReleaseWhenSettled => {
                    let (daemon, work) = (self.clone(), self.lifecycle.begin(Work::ExitCommit));
                    tokio::spawn(async move {
                        let _work = work;
                        let mut settled = handle.settled();
                        let _ = settled.wait_for(|settled| *settled).await;
                        daemon.release_ended_run(&id).await;
                    });
                }
            }
        }
        exits
    }

    /// Brings one agent back: commits a resume the daemon before left uncommitted, takes back its
    /// terminal, recovers its screen, registers its run, catches up on its session and starts its
    /// actor.
    async fn recover_agent(
        self: Arc<Self>,
        mut record: AgentRecord,
        run: Option<HeldAgent>,
        steps: Arc<AtomicU64>,
    ) -> anyhow::Result<Recovered> {
        let id = record.agent_id.clone();
        let adopted_resume = if let Some(run) = &run
            && record.exit.is_some()
            && run.pid != record.pid
        {
            self.commit_uncommitted_resume(&mut record, run)?;
            true
        } else {
            false
        };
        let stopped_by = record
            .creator
            .as_ref()
            .filter(|_| {
                record.exit.is_none()
                    && (record.creator_stop
                        || record.run_birth.as_ref().is_some_and(|birth| {
                            let process = ProcessIdentity {
                                pid: record.pid,
                                birth: birth.clone(),
                            };
                            self.runs.creator_stopped(&id, Some(&process))
                        }))
            })
            .map(|creator| {
                Stopper::agent(&AgentRef {
                    agent_id: creator.clone(),
                    machine_id: record
                        .creator_machine_id
                        .clone()
                        .unwrap_or_else(|| self.machine_id.clone()),
                })
            });
        let creator_stopped = stopped_by.is_some();
        let master = match &run {
            Some(run) => Some(self.runs.take_back(run).await.map_err(|error| {
                anyhow::anyhow!("could not take back the terminal of {id} from the keeper: {error}")
            })?),
            None => None,
        };
        let terminal = master.as_ref().and_then(PtyMaster::size);
        let narrow = agent::narrows_selector(record.rule.as_deref());
        let (screen, cols, rows) = self
            .recover_screen(&id, run.is_some(), adopted_resume, terminal, &steps, narrow)
            .await?;
        let (process, exit, then) = ended_or_running(&id, record.exit.as_ref(), run.is_some());
        let (tx, rx) = mpsc::channel(agent::MAX_QUEUED_COMMANDS);
        if let (Some(run), Some(master)) = (&run, &master) {
            let cwd = Path::new(&record.cwd);
            self.runs.register_recovered(
                run,
                master,
                exit.clone(),
                agent::FIRST_RUN,
                record.rule.as_deref(),
                cwd,
                exit_sink(tx.clone()),
                stopped_by.clone(),
            )?;
            if process == ProcessState::Running {
                let identity = ProcessIdentity {
                    pid: run.pid,
                    birth: run.birth.clone(),
                };
                let kept = blocking_in_place(|| {
                    self.store.adopt_legacy_run(&id, &identity)?;
                    self.store.relay_run(&id)
                })?;
                if kept
                    .as_ref()
                    .is_some_and(|kept| kept.version == 3 && kept.process == identity)
                    && record.pid == identity.pid
                    && record.run_birth.as_deref() == Some(identity.birth.as_str())
                    && !adopted_resume
                {
                    self.relay_bindings
                        .remember_legacy_run(&id, &identity, record.rule.as_deref());
                }
                if let Some(kept) = kept.filter(|kept| kept.version == 3)
                    && let Some(digest) = kept.digest
                {
                    self.runs.restore_credential(
                        run,
                        agent::FIRST_RUN,
                        facade_kernel::runtime::runs::RunCredentialRecord {
                            digest,
                            process: kept.process,
                        },
                    );
                }
            }
        }
        let follows_session = process == ProcessState::Running && self.runs.captures(&id);
        if follows_session {
            self.catch_up_on_session(&mut record).await;
        }
        let info = ManagedAgent {
            address: None,
            label: None,
            unreachable: false,
            agent_id: id.clone(),
            location_id: record.location_id,
            pid: Some(run.as_ref().map_or(record.pid, |run| run.pid)),
            process,
            cols: Some(cols),
            rows: Some(rows),
            exit,
            // The actor reads the state from the facts kept beside the screen, and the screen.
            state: ManagedAgentState::Unknown,
            state_detail: None,
            said: None,
            tools_state: ToolsState::NotInjected,
            tools_reason: None,
            guest: false,
            name: record.name,
            cli: record.cli,
            cwd: record.cwd,
            machine_id: self.machine_id.clone(),
            windows: record.windows,
            location_source_window: record.location_source_window,
            created_at: record.created_at,
            creator: record.creator,
            creator_machine_id: record.creator_machine_id,
            root: record.root,
            root_machine_id: Some(record.root_machine_id),
            yolo: record.yolo,
            session: record.session,
        };
        let mut state = self.kept_state(&id, &info, run.as_ref()).await?;
        if creator_stopped {
            state.kept.stopped = true;
            state.kept.stopped_by = stopped_by;
        }
        let launch_command = blocking_in_place(|| self.store.launch_command(&id))?;
        let actor = ActorStart {
            colors: facade_screen::TerminalColors::default(),
            info,
            master,
            screen,
            untouched_input: false,
            rule: record.rule,
            captures: follows_session,
            launch_command,
            deliveries: Arc::new(self.messages.delivery_handle()),
            observed_loss: matches!(then, Then::SaveExit(_)) && !creator_stopped,
            state,
        };
        let handle =
            agent::spawn(actor, rx, tx, self.changes.clone())?.with_start_prompt(record.prompt);
        steps.fetch_add(1, Ordering::Relaxed);
        Ok(Recovered {
            handle,
            then,
            follows_session,
        })
    }

    /// A resume the daemon before started and never committed: the keeper's run is the agent's
    /// now. Commits its full identity with the last committed YOLO setting.
    fn commit_uncommitted_resume(
        &self,
        record: &mut AgentRecord,
        run: &HeldAgent,
    ) -> anyhow::Result<()> {
        let id = &record.agent_id;
        let process = ProcessIdentity {
            pid: run.pid,
            birth: run.birth.clone(),
        };
        blocking_in_place(|| {
            self.store
                .record_restart(id, &process, record.yolo, None, None, None)
        })?;
        log(
            "info",
            &format!("committed the resumed run of {id}, process {}", run.pid),
        );
        record.pid = run.pid;
        record.run_birth = Some(process.birth);
        record.exit = None;
        record.creator_stop = false;
        Ok(())
    }

    /// The agent's screen and its size. A held run's screen is replayed from its log; an ended
    /// agent's stays in its files until something reads, shows or resumes it, so only its size is
    /// read now. An adopted resume also carries the size to use after clearing the old screen.
    async fn recover_screen(
        &self,
        id: &str,
        held: bool,
        adopted_resume: bool,
        terminal: Option<(u16, u16)>,
        steps: &Arc<AtomicU64>,
        narrow: bool,
    ) -> anyhow::Result<(ScreenStart, u16, u16)> {
        let folder = self.screens.folder(id);
        if !held {
            let (cols, rows) =
                tokio::task::spawn_blocking(move || agent::saved_size(&folder)).await?;
            return Ok((ScreenStart::Released, cols, rows));
        }
        // After a clean handover the log is whole, and output goes on in it.
        let handed_over_cleanly = crate::lifecycle::handed_over_cleanly();
        let (agent_id, steps) = (id.to_owned(), steps.clone());
        let recovered = tokio::task::spawn_blocking(move || {
            let step = || {
                steps.fetch_add(1, Ordering::Relaxed);
            };
            if handed_over_cleanly {
                agent::recover_after_clean_end(&folder, &agent_id, terminal, &step, narrow)
            } else {
                agent::recover(&folder, &agent_id, terminal, &step, narrow)
            }
        })
        .await?;
        facade_base::service::mark_for_test(&format!("screen-replayed-{id}"));
        let replayed_size = (recovered.screen.cols(), recovered.screen.rows());
        let restart_size = adopted_resume.then_some(terminal.unwrap_or(replayed_size));
        let (cols, rows) = restart_size.unwrap_or(replayed_size);
        let screen = ScreenStart::Recovered {
            screen: Box::new(recovered.screen),
            log: recovered.log,
            restart_size,
        };
        Ok((screen, cols, rows))
    }

    /// While no daemon read it, a running CLI may have reported a new session: read it once and
    /// commit a changed one. A failed commit is tried again on the follower's next read.
    async fn catch_up_on_session(&self, record: &mut AgentRecord) {
        let Some(reported) = self.runs.read_session(&record.agent_id).await else {
            return;
        };
        if reported == record.session {
            return;
        }
        let id = &record.agent_id;
        match blocking_in_place(|| self.store.record_session(id, reported.as_deref())) {
            Ok(()) => record.session = reported,
            Err(error) => log("warn", &format!("{error:#}; trying again on the next read")),
        }
    }

    /// What the daemon before kept of the agent's state, read before serving. A run with a stop
    /// pending ends by that stop; who asked for it is known only for its creator (LIFE-15).
    async fn kept_state(
        &self,
        id: &str,
        info: &ManagedAgent,
        run: Option<&HeldAgent>,
    ) -> anyhow::Result<StateStart> {
        let file = agent::state_file(&self.screens.folder(id));
        let mut kept = tokio::task::spawn_blocking({
            let file = file.clone();
            move || agent::read_kept(&file)
        })
        .await?;
        let keeper_stopping = run.is_some_and(|run| run.stopping);
        kept.stopped |= keeper_stopping;
        let process = run.map(|run| facade_base::process::ProcessIdentity {
            pid: run.pid,
            birth: run.birth.clone(),
        });
        let started = process
            .as_ref()
            .and_then(|process| {
                facade_base::unix_process::started_at(process)
                    .ok()
                    .flatten()
            })
            .or_else(|| run.and_then(|_| facade_base::time::parse_iso_time(&info.created_at)))
            .map_or_else(Instant::now, agent::instant_of);
        let start_slot = (info.process == ProcessState::Running
            && kept.awaiting_startup()
            && started.elapsed() < agent::MAX_START_TIME)
            .then(|| Box::new(self.startup_slots.restore()) as agent::StartSlot);
        Ok(StateStart {
            trust_note: None,
            tools_config: None,
            file,
            kept,
            keeper_stopping,
            started,
            process,
            start_slot,
        })
    }

    /// Takes up messages left pending before clients can issue any new input.
    pub(crate) async fn take_up_messages(
        self: &Arc<Self>,
        recovered_prompts: &HashSet<u64>,
    ) -> anyhow::Result<()> {
        // Deadlines are fixed now: time waiting for room in an input never lengthens a later one.
        let (now, started) = (SystemTime::now(), Instant::now());
        let mut typists: BTreeMap<String, TypistWork> = BTreeMap::new();
        let mut first_prompts = HashMap::new();
        for kept in self.messages.pending()? {
            let is_prompt = recovered_prompts.contains(&messages::number(&kept.message));
            if let Some((id, prompt)) = self.take_up(kept, is_prompt, now, started, &mut typists) {
                first_prompts.insert(id, prompt);
            }
        }
        for agent in self.agents() {
            self.watch_creator(&agent, first_prompts.remove(agent.id()));
        }
        for (id, work) in typists {
            let agent = self.get_agent(&id).expect("a running recipient");
            tokio::spawn(self.clone().feed_typist(agent, work));
        }
        Ok(())
    }

    /// Takes up one pending message: settles it, leaves it waiting, or gives it to its typist.
    fn take_up(
        self: &Arc<Self>,
        KeptMessage {
            message,
            paste,
            result_owed,
            notify_failure,
            ..
        }: KeptMessage,
        is_prompt: bool,
        now: SystemTime,
        started: Instant,
        typists: &mut BTreeMap<String, TypistWork>,
    ) -> Option<(String, PromptWatch)> {
        let recipient = self.get_agent(&message.to);
        let guest = recipient.as_ref().is_some_and(AgentHandle::is_guest);
        // Recover a Guest's bounded delivery so a replay can wait for its read or timeout.
        if guest && message.delivery.deadline.is_none() {
            return None;
        }
        let whereabouts = match &recipient {
            Some(agent) if agent.exit().borrow().is_some() => Recipient::Ended,
            Some(_) if !guest => Recipient::Running,
            _ => Recipient::NotListed,
        };
        let decided = messages::decide(&message, paste, whereabouts, now);
        // A start's prompt still owes its result, which describes its agent as the prompt settles.
        let number = messages::number(&message);
        let mut first_prompt = None;
        let owes = result_owed.zip(recipient).map(|(reference, agent)| {
            let prompt = PromptWatch::new(number);
            first_prompt = Some((agent.id().to_owned(), prompt.clone()));
            OwedResult::new(reference, prompt, move || agent.prompt_result_facts())
        });
        let settled = self
            .messages
            .take_up(message.clone(), paste.is_some(), is_prompt, owes);
        if notify_failure && let Some(work) = self.lifecycle.begin(Work::Send) {
            let daemon = self.clone();
            let sent = message.clone();
            let mut settled = settled.clone();
            tokio::spawn(async move {
                let _work = work;
                let answer = settled
                    .wait_for(Option::is_some)
                    .await
                    .ok()
                    .and_then(|result| result.clone());
                daemon.report_send_failure(&sent, answer);
            });
        }
        if message.delivery.deadline.is_none() && !matches!(decided, TakeUp::Settle(_)) {
            // A prompt whose delivery had not begun begins it now; a later restart keeps the rest.
            let deadline = facade_base::time::iso_time(now + crate::delivery_limit());
            self.messages.begin_prompt(number, &deadline, None);
        }
        match decided {
            TakeUp::Settle(outcome) => {
                if let Some(paste) = paste
                    && outcome == Outcome::UNCONFIRMED
                {
                    log(
                        "warn",
                        &format!(
                            "#{}'s CLI may still be inside a paste: the daemon before this one ended while pasting #m{paste} into it",
                            message.to
                        ),
                    );
                }
                self.messages.settle(&[number], outcome);
            }
            TakeUp::Wait(left) => self.await_settlement((message, settled), started + left),
            TakeUp::Type(left) => typists.entry(message.to.clone()).or_default().push((
                started + left,
                (message, settled),
                is_prompt,
            )),
        }
        first_prompt
    }

    /// Feeds `agent`'s typist the messages that still need pasting. Each waits for room in the
    /// agent's input until its deadline, as a sent message does.
    async fn feed_typist(self: Arc<Self>, agent: AgentHandle, messages: TypistWork) {
        for (deadline, (message, settled), first_prompt) in messages {
            let handed = if first_prompt {
                let typing = MessageTyping::start_prompt(
                    self.message_text(&message),
                    messages::number(&message),
                    deadline,
                    crate::delivery::submission_of(&message),
                );
                self.hand_message_typing(&agent, messages::number(&message), typing, deadline)
                    .await
            } else {
                self.hand_to_typist(&agent, &message, deadline).await
            };
            if handed {
                self.await_settlement((message, settled), deadline);
            }
        }
    }

    /// Settles a message taken up at the restart, in a task of its own, where nothing else settles
    /// it by `deadline` and the graces. Nobody waits for its response.
    fn await_settlement(self: &Arc<Self>, (message, mut settled): Delivering, deadline: Instant) {
        let (daemon, number) = (self.clone(), messages::number(&message));
        tokio::spawn(async move {
            daemon
                .messages
                .settle_by_deadline(number, &mut settled, deadline)
                .await;
        });
    }
}

/// Whether a recovered agent is running or ended, its exit, and what is left once it is listed. A
/// saved exit wins over a held run, even one the keeper reports running.
fn ended_or_running(
    id: &str,
    saved: Option<&ProcessExit>,
    held: bool,
) -> (ProcessState, Option<ProcessExit>, Then) {
    match (saved, held) {
        (Some(exit), true) => (
            ProcessState::Ended,
            Some(exit.clone()),
            Then::ReleaseWhenSettled,
        ),
        (Some(exit), false) => (ProcessState::Ended, Some(exit.clone()), Then::Nothing),
        (None, true) => (ProcessState::Running, None, Then::Nothing),
        (None, false) => {
            log(
                "warn",
                &format!(
                    "no keeper or daemon held {id}'s terminal, so it closed; listing it as ended"
                ),
            );
            let exit = ProcessExit {
                code: None,
                signal: None,
                reason: Some(EndReason::TerminalClosed),
                at: facade_base::time::iso_now(),
            };
            (
                ProcessState::Ended,
                Some(exit.clone()),
                Then::SaveExit(exit),
            )
        }
    }
}
