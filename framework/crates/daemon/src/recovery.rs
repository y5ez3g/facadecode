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
//! A pending message keeps what is left of its deadline, never more than a whole delivery's time,
//! and `messages::decide` says what becomes of it. For each running agent, the paste its typist was
//! in goes first, then its other messages in the order they were sent; each agent's typist is fed
//! in a task of its own, so serving does not wait for room in any agent's input.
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
    model::message::{DeliveryFailure, Message, TextWritten},
};
use tokio::sync::{Semaphore, mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::agent::{
    self, ActorStart, AgentHandle, Input, MessageTyping, ScreenStart, StateStart, Submission,
};
use crate::lifecycle::Work;
use crate::messages::{self, Outcome, OwedResult, PromptWatch, Recipient, Settled, TakeUp};
use crate::operations::exit_sink;
use crate::store::{AgentRecord, DraftProof, KeptMessage, KeptPaste, PasteHeader};
use crate::{Daemon, PASTE_SEPARATOR, Sender, blocking_in_place};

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

/// A paste a typist was in before the restart: every message that went in it as it was pasted,
/// those still pending, and the earliest of their deadlines.
struct BegunPaste {
    typings: Vec<MessageTyping>,
    previous_text: Option<String>,
    draft: Option<DraftProof>,
    pending: Vec<Delivering>,
    deadline: Instant,
}

/// What one running agent's typist is given at a restart.
#[derive(Default)]
struct TypistWork {
    /// Pastes begun before the restart, by number: the earliest deadline and the pending messages.
    pastes: BTreeMap<u64, (Instant, Vec<Delivering>)>,
    /// Messages to deliver, in the order they were sent, with their deadlines.
    messages: Vec<(Instant, Delivering, bool)>,
}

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
                        crate::runs::KeeperOnly::Unreadable
                    } else {
                        crate::runs::KeeperOnly::NoRecord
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
                    crate::runs::FirstRead::AfterOutput,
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
        let (screen, cols, rows) = self
            .recover_screen(&id, run.is_some(), adopted_resume, terminal, &steps)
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
                        crate::runs::RunCredentialRecord {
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
            deliveries: self.messages.delivery_handle(),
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
                agent::recover_after_clean_end(&folder, &agent_id, terminal, &step)
            } else {
                agent::recover(&folder, &agent_id, terminal, &step)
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
            handed_over_cleanly,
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
            .then(|| self.startup_slots.restore());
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

    /// Takes up the messages the daemon before left pending, before clients are served (see the
    /// module's comment). A typist settles one paste before it begins the next, so an agent has at
    /// most one begun paste; more, which only a settlement the store could not write leaves, all
    /// fail as unconfirmed.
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
        for (recipient, paste) in self.messages.settled_cleanups()? {
            if self
                .get_agent(&recipient)
                .is_some_and(|agent| !agent.is_guest() && agent.exit().borrow().is_none())
            {
                typists
                    .entry(recipient)
                    .or_default()
                    .pastes
                    .entry(paste)
                    .or_insert((started, Vec::new()));
            }
        }
        for agent in self.agents() {
            self.watch_creator(&agent, first_prompts.remove(agent.id()))
                .await;
        }
        let mut restoring = JoinSet::new();
        for (id, work) in typists {
            let agent = self.get_agent(&id).expect("a running recipient");
            let begun = self.begun_paste(&id, work.pastes)?;
            let daemon = self.clone();
            restoring.spawn(async move {
                if let Some(begun) = begun {
                    daemon.finish_paste(&agent, begun).await;
                }
                tokio::spawn(daemon.feed_typist(agent, work.messages));
            });
        }
        // An actor must have the evidence it revokes before it can accept a client's keys.
        while let Some(restored) = restoring.join_next().await {
            restored?;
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
        let to = message.to.clone();
        match decided {
            TakeUp::Settle(outcome) => self.messages.settle(&[number], outcome),
            TakeUp::Wait(left) => self.await_settlement((message, settled), started + left),
            TakeUp::Type(left) => typists.entry(to).or_default().messages.push((
                started + left,
                (message, settled),
                is_prompt,
            )),
            TakeUp::FinishPaste { paste, left } => {
                let deadline = started + left;
                let (earliest, pending) = typists
                    .entry(to)
                    .or_default()
                    .pastes
                    .entry(paste)
                    .or_insert((deadline, Vec::new()));
                *earliest = (*earliest).min(deadline);
                pending.push((message, settled));
            }
        }
        first_prompt
    }

    /// The one paste `id`'s typist is to finish, rebuilt as it was pasted. Logs that its CLI may
    /// still be inside a paste; fails them all as unconfirmed where there is more than one.
    fn begun_paste(
        &self,
        id: &str,
        pastes: BTreeMap<u64, (Instant, Vec<Delivering>)>,
    ) -> anyhow::Result<Option<BegunPaste>> {
        if pastes.is_empty() {
            return Ok(None);
        }
        let pending = || {
            pastes
                .values()
                .flat_map(|(_, pending)| pending.iter().map(|(m, _)| m))
        };
        let ids: Vec<String> = pastes.keys().map(|number| format!("#m{number}")).collect();
        log(
            "warn",
            &format!(
                "#{id}'s CLI may still be inside a paste: the daemon before this one ended while \
                 pasting {} into it",
                ids.join(", ")
            ),
        );
        if pastes.len() > 1 {
            let numbers: Vec<u64> = pending().map(messages::number).collect();
            self.messages.settle(&numbers, Outcome::UNCONFIRMED);
            return Ok(None);
        }
        let (paste, (deadline, pending)) = pastes.into_iter().next().expect("one paste");
        // An already expired paste enters the typist at its deadline, with no time to submit.
        let deadline = deadline.max(Instant::now());
        let KeptPaste {
            messages,
            header_version,
            draft,
        } = self.messages.paste_messages(paste)?;
        if messages.is_empty()
            || (pending.is_empty() && draft.and_then(|proof| proof.cleanup).is_none())
        {
            return Ok(None);
        }
        let Some(header) =
            header_version.map_or(Some(PasteHeader::NumberFirst), PasteHeader::from_version)
        else {
            let numbers: Vec<_> = pending
                .iter()
                .map(|(message, _)| messages::number(message))
                .collect();
            self.messages.settle(&numbers, Outcome::UNCONFIRMED);
            return Ok(None);
        };
        let previous_text = header_version.is_none().then(|| {
            messages
                .iter()
                .map(|message| self.render_message_text(message, PasteHeader::Legacy))
                .collect::<Vec<_>>()
                .join(PASTE_SEPARATOR)
        });
        let typings = messages
            .iter()
            .map(|message| {
                let said = Submission {
                    text: message.text.clone(),
                    sender: Sender {
                        from: message.from.clone(),
                        from_name: message.from_name.clone(),
                    },
                };
                MessageTyping::new(
                    self.render_message_text(message, header),
                    messages::number(message),
                    deadline,
                    said,
                )
            })
            .collect();
        Ok(Some(BegunPaste {
            typings,
            previous_text,
            draft,
            pending,
            deadline,
        }))
    }

    /// Feeds `agent`'s typist the messages that still need pasting. Each waits for room in the
    /// agent's input until its deadline, as a sent message does.
    async fn feed_typist(
        self: Arc<Self>,
        agent: AgentHandle,
        messages: Vec<(Instant, Delivering, bool)>,
    ) {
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

    /// Gives `agent`'s typist the begun paste to finish; its pending messages settle by its
    /// deadline.
    async fn finish_paste(self: &Arc<Self>, agent: &AgentHandle, begun: BegunPaste) {
        let BegunPaste {
            typings,
            previous_text,
            draft,
            pending,
            deadline,
        } = begun;
        let numbers: Vec<u64> = pending
            .iter()
            .map(|(message, _)| messages::number(message))
            .collect();
        let handed = tokio::time::timeout_at(
            deadline.max(Instant::now()) + messages::RESPONSE_GRACE,
            self.hand_input(
                agent,
                Input::BegunPaste {
                    messages: typings,
                    previous_text,
                    draft,
                },
                crate::delivery::InputWait::Always,
            ),
        )
        .await;
        match handed {
            Ok(Ok(())) => {
                for delivering in pending {
                    self.await_settlement(delivering, deadline);
                }
            }
            Ok(Err(_ended)) => {
                let ended = Outcome::Failed {
                    reason: DeliveryFailure::Ended,
                    text_written: TextWritten::Unknown,
                    enter_written: None,
                    seen: None,
                };
                self.messages.settle(&numbers, ended);
            }
            Err(_late) => self.messages.settle(&numbers, Outcome::UNCONFIRMED),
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
