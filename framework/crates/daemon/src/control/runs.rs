//! Startup recovery: before any client is served, every agent the store keeps comes back. The
//! messages the daemon before this one left pending are taken up after that, in `bus/delivery/mod.rs`.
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

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use facade_base::model::agent::{AgentRef, ManagedAgent, ManagedAgentState, Stopper, ToolsState};
use facade_base::process::ProcessState;
use facade_base::task::blocking_in_place;
use facade_kernel::runtime::{
    DaemonEnd, Events, Installed, KeeperReports, KnownAgent, KnownAgents, Recovered, RecoveredRun,
    Recovery, RunCredential, SavedRun, SessionUpdate, StartSlot,
};

use crate::Daemon;
use crate::records::agents::AgentHandle;
use crate::records::store::AgentRecord;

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
}

impl Daemon {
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
        let end = if crate::records::lifecycle::handed_over_cleanly() {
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
        let mut agents = self.agents.lock().unwrap();
        let mut recovered = Vec::new();
        for (agent, installed, draining) in installed {
            agents.insert(agent.id().to_owned(), agent.clone());
            recovered.push(RecoveredAgent {
                agent,
                events: installed.mark_listed(),
                draining,
            });
        }
        drop(agents);
        Ok((recovered, reports))
    }

    /// What the runtime needs to know of a record.
    fn known(&self, record: &AgentRecord) -> KnownAgent {
        let creator_machine = record.creator_machine_id.as_ref();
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
                    machine_id: creator_machine.unwrap_or(&self.machine_id).clone(),
                })
            }),
            creator_stopped: record.creator_stop,
        }
    }

    /// Commits what `recovered` says that its record does not, then installs the agent: a resume
    /// the daemon before left uncommitted, and the session its CLI reported meanwhile. Says as well
    /// whether its exit is saved, and its last output still to be read.
    fn install_recovered(
        &self,
        recovered: Recovered,
        mut record: AgentRecord,
    ) -> anyhow::Result<(AgentHandle, Installed, bool)> {
        let id = record.agent_id.clone();
        let facts = recovered.facts();
        let (mut credential, mut slot) = (None, None);
        if let RecoveredRun::Running {
            process,
            unsaved_resume,
            starting,
        } = &facts.run
        {
            if *unsaved_resume {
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
                && !unsaved_resume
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
            slot = starting.then(|| StartSlot::new(self.startup_slots.restore()));
        }
        let session = match &facts.session {
            SessionUpdate::Unchanged => record.session.clone(),
            SessionUpdate::Cleared => None,
            SessionUpdate::Changed(session) => Some(session.clone()),
        };
        if session != record.session {
            match blocking_in_place(|| self.store.record_session(&id, session.as_deref())) {
                Ok(()) => record.session = session,
                Err(error) => log("warn", &format!("{error:#}; trying again on the next read")),
            }
        }
        let draining = facts.run == RecoveredRun::Draining;
        let installed = recovered.install(SavedRun {
            session: record.session,
            launch_command: blocking_in_place(|| self.store.launch_command(&id))?,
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
        let runs = installed.agent().clone();
        let agent = AgentHandle::new(runs, agent, record.rule, record.prompt);
        Ok((agent, installed, draining))
    }
}
