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
//! The runtime brings the agents back and takes what the keeper holds. What it finds that a record
//! does not say is committed here, before that agent is installed and listed.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use facade_base::process::ProcessState;
use facade_base::{
    model::agent::{AgentRef, ManagedAgent, ManagedAgentState, Stopper, ToolsState},
    model::message::Message,
};
use facade_kernel::runtime::ledger::Outcome;
use facade_kernel::runtime::{Events, Recorded, Recovered, RunCredential, Saved, StartSlot};
use tokio::sync::watch;
use tokio::time::Instant;

use crate::agents::AgentHandle;
use crate::lifecycle::Work;
use crate::messages::{self, OwedResult, PromptWatch, Recipient, Settled, TakeUp};
use crate::store::{AgentRecord, KeptMessage};
use crate::{Daemon, blocking_in_place};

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

/// An agent that is back and listed, and what its run reports from now on.
pub(crate) struct RecoveredAgent {
    pub(crate) agent: AgentHandle,
    pub(crate) events: Events,
    /// Its exit is saved, and its last output is still to be read.
    pub(crate) draining: bool,
}

/// A message delivered again, with the receiver of its settlement.
type Delivering = (Message, watch::Receiver<Option<Settled>>);

/// Deadline, message with its settlement, and whether it is the first prompt.
type TypistWork = Vec<(Instant, Delivering, bool)>;

impl Daemon {
    /// Recovers and lists every readable agent at once. Takes every run the keeper holds, those of
    /// unreadable records too, and stops the ones without a record; deletes screen and run folders
    /// without records. Fails where a terminal cannot be taken back from the keeper.
    pub(crate) async fn recover(
        &self,
        records: Vec<AgentRecord>,
        agent_ids: &HashSet<String>,
        progress: &RecoveryProgress,
    ) -> anyhow::Result<Vec<RecoveredAgent>> {
        let unreadable = (agent_ids.iter())
            .filter(|id| self.records.is_unreadable(id))
            .cloned()
            .collect();
        let recorded = records.iter().map(|record| self.recorded(record)).collect();
        let mut records: HashMap<String, AgentRecord> = records
            .into_iter()
            .map(|record| (record.agent_id.clone(), record))
            .collect();
        let back = self
            .runtime
            .recover(
                recorded,
                &unreadable,
                Arc::new(self.messages.delivery_handle()),
                crate::lifecycle::handed_over_cleanly(),
                &progress.steps,
            )
            .await?;
        let mut recovered = Vec::new();
        for agent in back {
            let record = records.remove(agent.id());
            let record = record.expect("only recorded agents come back");
            recovered.push(self.install_recovered(agent, record)?);
        }
        let mut agents = self.agents.lock().unwrap();
        for back in &recovered {
            agents.insert(back.agent.id().to_owned(), back.agent.clone());
        }
        drop(agents);
        Ok(recovered)
    }

    /// What the runtime needs to know of a record.
    fn recorded(&self, record: &AgentRecord) -> Recorded {
        let creator_machine = record.creator_machine_id.as_ref();
        Recorded {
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
                    machine_id: creator_machine.unwrap_or(&self.machine_id).clone(),
                })
            }),
            creator_stopped: record.creator_stop,
        }
    }

    /// Commits what `recovered` says that its record does not, then installs the agent: a resume
    /// the daemon before left uncommitted, and the session its CLI reported meanwhile.
    fn install_recovered(
        &self,
        recovered: Recovered,
        mut record: AgentRecord,
    ) -> anyhow::Result<RecoveredAgent> {
        let id = record.agent_id.clone();
        let facts = recovered.facts();
        let mut credential = None;
        if let Some(process) = &facts.running {
            if facts.unsaved_resume {
                // The keeper's run is the agent's now, with the last committed YOLO setting.
                blocking_in_place(|| {
                    self.store
                        .record_restart(&id, process, record.yolo, None, None, None)
                })?;
                log(
                    "info",
                    &format!("committed the resumed run of {id}, process {}", process.pid),
                );
            }
            let kept = blocking_in_place(|| {
                self.store.adopt_legacy_run(&id, process)?;
                self.store.relay_run(&id)
            })?
            .filter(|kept| kept.version == 3);
            if kept.as_ref().is_some_and(|kept| kept.process == *process)
                && record.pid == process.pid
                && record.run_birth.as_deref() == Some(process.birth.as_str())
                && !facts.unsaved_resume
            {
                self.relay_bindings
                    .remember_legacy_run(&id, process, record.rule.as_deref());
            }
            credential = kept.and_then(|kept| {
                Some(RunCredential {
                    digest: kept.digest?,
                    process: kept.process,
                })
            });
        }
        if let Some(session) = &facts.session {
            match blocking_in_place(|| self.store.record_session(&id, session.as_deref())) {
                Ok(()) => record.session = session.clone(),
                Err(error) => log("warn", &format!("{error:#}; trying again on the next read")),
            }
        }
        let draining = facts.draining;
        let saved = Saved {
            session: record.session,
            launch_command: blocking_in_place(|| self.store.launch_command(&id))?,
            credential,
            slot: (facts.starting).then(|| Box::new(self.startup_slots.restore()) as StartSlot),
        };
        let (runs, events) = recovered.install(saved)?;
        let agent = ManagedAgent {
            address: None,
            label: None,
            unreachable: false,
            agent_id: id,
            name: record.name,
            cli: record.cli,
            location_id: record.location_id,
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
        Ok(RecoveredAgent {
            agent: AgentHandle::new(runs, agent, record.rule, record.prompt),
            events,
            draining,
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
            Some(agent) if agent.exit().is_some() => Recipient::Ended,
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
            if self
                .hand_to_typist(&agent, &message, deadline, first_prompt)
                .await
            {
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
