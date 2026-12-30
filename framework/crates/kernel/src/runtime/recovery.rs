//! The recovery of what the daemon before this one left: every agent the records know comes back
//! as its record, the keeper and its files have it, and every run the keeper holds is taken.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use facade_base::api_v1::keeper::HeldAgent;
use facade_base::model::agent::{ManagedAgentState, Stopper};
use facade_base::model::terminal::TerminalColors;
use facade_base::process::{EndReason, ProcessExit, ProcessIdentity, ProcessState};
use facade_base::task::blocking_in_place;
use facade_base::terminal::PtyMaster;
use facade_base::test_points::mark_for_test;
use facade_kernel::interface::Cli;
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::agent::{self, ActorStart, AgentCommand, FIRST_RUN, Kept, ScreenStart, StateStart};
use super::events::Reporter;
use super::runs::{FirstRead, KeeperOnly, RunEvent};
use super::{
    EndCause, Events, Installed, Left, RunCredential, RunEnd, RunId, Runtime, StartSlot, Status,
    exit_sink, log,
};
use crate::runtime::catalog;

/// How many agents come back at once: bounds the keeper's requests and the memory that replaying
/// their screens takes.
const MAX_RECOVERIES_IN_FLIGHT: usize = 16;

/// The agents that the daemon's records know, for [`Recovery::recover`].
#[derive(Clone, Debug, Default)]
pub struct KnownAgents {
    /// The agents whose records this build can read.
    pub readable: Vec<KnownAgent>,
    /// Those whose record this build cannot read.
    pub unreadable: HashSet<String>,
}

/// An agent as its record has it.
#[derive(Clone, Debug)]
pub struct KnownAgent {
    /// The agent's ID.
    pub id: String,
    /// The name of the CLI rule it was started by.
    pub rule: Option<String>,
    /// The agent's working folder.
    pub cwd: String,
    /// The recorded process ID for the run.
    pub pid: u32,
    /// When that process started, where the record has it.
    pub birth: Option<String>,
    /// The process's exit details, if recorded.
    pub exit: Option<ProcessExit>,
    /// The CLI's session ID, if recorded.
    pub session: Option<String>,
    /// The agent's creation time in UTC, formatted according to ISO 8601.
    pub created_at: String,
    /// The agent that started this one, if any.
    pub creator: Option<Stopper>,
}

/// How the daemon before this one ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DaemonEnd {
    /// It handed over in full: the screen logs hold all that it read.
    Clean,
    /// It did not, or nothing says so.
    Unclean,
}

/// Told each time the recovery gets a step further, from any thread.
type Step = Arc<dyn Fn() + Send + Sync>;

/// What the daemon before this one left running, to be taken back.
#[must_use = "what the keeper holds is not taken back until this recovers"]
pub struct Recovery {
    pub(super) runtime: Runtime,
    pub(super) held: Vec<HeldAgent>,
    pub(super) reports: mpsc::UnboundedReceiver<RunEvent>,
}

impl Recovery {
    /// Brings back the readable agents and takes every run the keeper holds: one whose record is
    /// unreadable is held as it is, one without a record is stopped. Deletes the screen and run
    /// folders of agents that have no record. Fails where a terminal cannot be taken back.
    pub async fn recover(
        self,
        known: KnownAgents,
        end: DaemonEnd,
        step: Arc<dyn Fn() + Send + Sync>,
    ) -> anyhow::Result<(Vec<Recovered>, KeeperReports)> {
        let Recovery {
            runtime,
            held,
            reports,
        } = self;
        let KnownAgents {
            readable,
            unreadable,
        } = known;
        let mut held: HashMap<String, HeldAgent> = held
            .into_iter()
            .map(|run| (run.agent_id.clone(), run))
            .collect();
        let mut recorded = unreadable.clone();
        recorded.extend(readable.iter().map(|agent| agent.id.clone()));
        let projects = (readable.iter())
            .filter_map(|agent| {
                let cli = catalog::cli_if_valid(agent.rule.as_deref())?;
                Some((cli, PathBuf::from(&agent.cwd)))
            })
            .collect();
        let slots = Arc::new(Semaphore::new(MAX_RECOVERIES_IN_FLIGHT));
        let mut recoveries = JoinSet::new();
        for agent in readable {
            let run = held.remove(&agent.id);
            let (runtime, slots, step) = (runtime.clone(), slots.clone(), step.clone());
            recoveries.spawn(async move {
                let _slot = slots.acquire_owned().await?;
                let recovered = runtime.recover_agent(agent, run, end, &step).await;
                step();
                recovered
            });
        }
        for (id, run) in held {
            let record = if unreadable.contains(&id) {
                KeeperOnly::Unreadable
            } else {
                KeeperOnly::NoRecord
            };
            let taken = runtime.0.runs.take_keeper_only(run, record).await;
            taken.map_err(|error| {
                anyhow::anyhow!("could not take back a run from the keeper: {error}")
            })?;
            step();
        }
        blocking_in_place(|| {
            runtime.0.screens.delete_without_records(&recorded);
            runtime.0.runs.delete_folders_without_records(&recorded);
        });
        let mut recovered = Vec::new();
        while let Some(agent) = recoveries.join_next().await {
            recovered.push(agent??);
        }
        let reports = KeeperReports {
            runtime,
            reports,
            projects,
        };
        Ok((recovered, reports))
    }
}

/// What the keeper reports, kept until every recovered agent is saved and installed.
#[must_use = "no exit is learned until these are served"]
pub struct KeeperReports {
    runtime: Runtime,
    reports: mpsc::UnboundedReceiver<RunEvent>,
    /// The CLI and project folder of each agent in the daemon's records.
    projects: Vec<(&'static Cli, PathBuf)>,
}

impl KeeperReports {
    /// Starts background cleanup of unused project entries and listens for keeper reports for the
    /// lifetime of the daemon.
    pub fn serve(self) {
        let KeeperReports {
            runtime,
            mut reports,
            projects,
        } = self;
        let cleaned = runtime.clone();
        tokio::task::spawn_blocking(move || {
            cleaned.0.runs.release_unused_project_files(projects);
        });
        runtime.0.runs.serve_keeper();
        tokio::spawn(async move {
            while let Some(report) = reports.recv().await {
                match report {
                    RunEvent::StopAccepted(stop) => runtime.0.runs.confirm_stop(stop),
                    RunEvent::Exited { id, exit } => runtime.0.runs.record_exit(&id, exit),
                }
            }
        });
    }
}

/// An agent back from the daemon before, which nobody can find yet. It is saved, then installed.
#[must_use = "the agent is not back until it is installed"]
pub struct Recovered {
    runtime: Runtime,
    facts: RecoveredFacts,
    captures: bool,
    /// The run, where the keeper holds it.
    held: Option<HeldAgent>,
    left: Option<Left>,
    start: ActorStart,
    commands: mpsc::Sender<AgentCommand>,
    mailbox: mpsc::Receiver<AgentCommand>,
    reporter: Reporter,
    events: Events,
}

/// What a daemon learns of an agent it recovers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveredFacts {
    /// The state of the agent's run.
    pub run: RecoveredRun,
    /// The session ID to store in the recovered agent's record, or `None` to clear it.
    pub session: Option<String>,
}

/// What a recovered agent's run is at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecoveredRun {
    /// The keeper still holds the run and the daemon has no record of its exit.
    Running {
        /// The process ID and start time for this run.
        process: ProcessIdentity,
        /// The daemon before started this run as a resume and ended before it saved it.
        unsaved_resume: bool,
        /// Whether the run is still starting, which takes a [`StartSlot`].
        starting: bool,
    },
    /// Its exit was saved before, and its last output is still to be read:
    /// [`Event::Drained`](super::Event::Drained) follows.
    Draining,
    /// It ended, and the keeper does not hold it. Where its exit was not saved before,
    /// [`Event::Exited`](super::Event::Exited) follows.
    Ended,
}

/// What the daemon's records add to a recovered agent as it is installed.
#[derive(Default)]
pub struct SavedRun {
    /// The session they hold now.
    pub session: Option<String>,
    /// The command of its run as people see it.
    pub launch_command: Option<String>,
    /// What its relays are known by.
    pub credential: Option<RunCredential>,
    /// The startup slot reserved for the run, if it is still starting.
    pub slot: Option<StartSlot>,
}

impl Runtime {
    /// Takes an agent back as its record and the keeper have it: its terminal, screen and state,
    /// and the session its CLI reported while no daemon ran. A saved exit wins over a held run,
    /// even one the keeper reports running, unless that run is another process.
    async fn recover_agent(
        &self,
        record: KnownAgent,
        held: Option<HeldAgent>,
        end: DaemonEnd,
        step: &Step,
    ) -> anyhow::Result<Recovered> {
        let (id, runs) = (record.id, &self.0.runs);
        let process = held.as_ref().map(|run| ProcessIdentity {
            pid: run.pid,
            birth: run.birth.clone(),
        });
        let unsaved_resume = record.exit.is_some()
            && process
                .as_ref()
                .is_some_and(|process| process.pid != record.pid);
        let saved_exit = record.exit.filter(|_| !unsaved_resume);
        // LIFE-15: where the creator stopped the run, that is known.
        let recorded_process = if unsaved_resume {
            process.clone()
        } else {
            record.birth.map(|birth| ProcessIdentity {
                pid: record.pid,
                birth,
            })
        };
        let stopped_by = record.creator.filter(|_| {
            saved_exit.is_none()
                && recorded_process
                    .as_ref()
                    .is_some_and(|process| runs.creator_stopped(&id, Some(process)))
        });
        let master = match &held {
            Some(run) => Some(runs.take_back(run).await.map_err(|error| {
                anyhow::anyhow!("could not take back the terminal of {id} from the keeper: {error}")
            })?),
            None => None,
        };
        let terminal = master.as_ref().and_then(PtyMaster::size);
        let folder = self.0.screens.folder(&id);
        let (screen, size) = if held.is_some() {
            replay_screen(&id, folder.clone(), terminal, unsaved_resume, end, step).await?
        } else {
            // It stays in its files until something reads, shows or resumes it.
            let folder = folder.clone();
            let size = tokio::task::spawn_blocking(move || agent::saved_size(&folder)).await?;
            (ScreenStart::Released, size)
        };
        let (commands, mailbox) = mpsc::channel(agent::MAX_QUEUED_COMMANDS);
        let (reporter, events) = Reporter::new(RunId(FIRST_RUN));
        let (sink, reported) = exit_sink(commands.clone());
        if let (Some(run), Some(master)) = (&held, &master) {
            runs.register_recovered(
                run,
                master,
                saved_exit.clone(),
                FIRST_RUN,
                record.rule.as_deref(),
                Path::new(&record.cwd),
                sink,
                stopped_by.clone(),
            )?;
        }
        let (exit, left) = match (saved_exit, held.is_some()) {
            (Some(exit), true) => (Some(exit), Some(Left::Output)),
            (Some(exit), false) => {
                // A daemon that ended first, or an earlier version, left the files of its last run.
                blocking_in_place(|| runs.retire_files(&id));
                (Some(exit), None)
            }
            (None, true) => (None, Some(Left::Run(reported))),
            (None, false) => {
                log(
                    "warn",
                    &format!(
                        "no keeper or daemon held {id}'s terminal, so it closed; listing it as \
                         ended"
                    ),
                );
                let exit = ProcessExit {
                    code: None,
                    signal: None,
                    reason: Some(EndReason::TerminalClosed),
                    at: facade_base::time::iso_now(),
                };
                let cause = if stopped_by.is_some() {
                    EndCause::StoppedByCreator
                } else {
                    EndCause::Exited
                };
                let end = RunEnd {
                    exit: exit.clone(),
                    cause,
                };
                (Some(exit), Some(Left::Exit(end)))
            }
        };
        let running = exit.is_none();
        // A saved exit can still leave a terminal to drain. Its final bytes can name
        // the session to resume, just as they can during an ordinary exit (START-16, LIFE-25).
        let captures = held.is_some() && runs.captures(&id);
        let session = if captures {
            runs.current_session(&id, record.session.clone()).await
        } else {
            record.session.clone()
        };
        let resume_reports = (catalog::cli_if_valid(record.rule.as_deref()).filter(|_| captures))
            .and_then(|cli| blocking_in_place(|| runs.resume_reports(&id, cli)));
        let mut kept = tokio::task::spawn_blocking({
            let folder = folder.clone();
            move || Kept::read(&folder)
        })
        .await?;
        // A run with a stop pending ends by that stop; who asked for it is known only for its
        // creator (LIFE-15).
        kept.stopped |= held.as_ref().is_some_and(|run| run.stopping);
        if stopped_by.is_some() {
            (kept.stopped, kept.stopped_by) = (true, stopped_by);
        }
        let started = process
            .as_ref()
            .and_then(|process| {
                facade_base::process::started_at(process)
                    .ok()
                    .flatten()
                    .or_else(|| facade_base::time::parse_iso_time(&record.created_at))
            })
            .map_or_else(Instant::now, agent::instant_of);
        let run = match (&left, &process) {
            (Some(Left::Run(_)), Some(process)) => RecoveredRun::Running {
                process: process.clone(),
                unsaved_resume,
                starting: kept.awaiting_startup() && started.elapsed() < agent::MAX_START_TIME,
            },
            (Some(Left::Output), _) => RecoveredRun::Draining,
            _ => RecoveredRun::Ended,
        };
        Ok(Recovered {
            runtime: self.clone(),
            facts: RecoveredFacts { run, session },
            captures,
            left,
            start: ActorStart {
                status: Status {
                    pid: Some(process.as_ref().map_or(record.pid, |process| process.pid)),
                    process: if running {
                        ProcessState::Running
                    } else {
                        ProcessState::Ended
                    },
                    exit,
                    cols: Some(size.0),
                    rows: Some(size.1),
                    session: record.session,
                    // The actor reads the state from the facts kept beside the screen, and the
                    // screen.
                    ..Status::new(ManagedAgentState::Unknown)
                },
                id,
                master,
                screen,
                untouched_input: false,
                colors: TerminalColors::default(),
                rule: record.rule,
                resume_reports,
                allow_auto_answer: false,
                launch_command: None,
                deliveries: self.0.ledger.clone(),
                state: StateStart {
                    folder,
                    kept,
                    started,
                    process,
                    start_slot: None,
                },
            },
            held,
            commands,
            mailbox,
            reporter,
            events,
        })
    }
}

/// Replays the screen of held run `id` from its log. That of a resume nobody saved also has the
/// size to take once the screen of the run before is cleared.
async fn replay_screen(
    id: &str,
    folder: PathBuf,
    terminal: Option<(u16, u16)>,
    unsaved_resume: bool,
    end: DaemonEnd,
    step: &Step,
) -> anyhow::Result<(ScreenStart, (u16, u16))> {
    let (name, step) = (id.to_owned(), step.clone());
    let clean = end == DaemonEnd::Clean;
    let recovered = tokio::task::spawn_blocking(move || {
        agent::recover_screen(&folder, &name, terminal, clean, &*step)
    })
    .await?;
    mark_for_test(&format!("screen-replayed-{id}"));
    let replayed = (recovered.screen.cols(), recovered.screen.rows());
    let restart_size = unsaved_resume.then_some(terminal.unwrap_or(replayed));
    let screen = ScreenStart::Recovered {
        screen: Box::new(recovered.screen),
        log: recovered.log,
        restart_size,
    };
    Ok((screen, restart_size.unwrap_or(replayed)))
}

impl Recovered {
    /// Returns the agent's ID.
    pub fn id(&self) -> &str {
        &self.start.id
    }

    /// Returns the run state and session update for the recovered agent.
    pub fn facts(&self) -> &RecoveredFacts {
        &self.facts
    }

    /// Installs the agent, with what the daemon's records add now that they are up to date.
    pub fn install(self, saved: SavedRun) -> anyhow::Result<Installed> {
        let mut start = self.start;
        if let (Some(held), Some(credential)) = (&self.held, saved.credential) {
            (self.runtime.0.runs).restore_credential(held, FIRST_RUN, credential);
        }
        start.status.session = saved.session.clone();
        start.launch_command = saved.launch_command;
        start.state.start_slot = saved.slot;
        let cli = catalog::cli_if_valid(start.rule.as_deref());
        let handle = agent::spawn(start, self.mailbox, self.commands, self.reporter.clone())?;
        let status = handle.status();
        let agent = self.runtime.agent(handle, cli);
        if let Some(left) = self.left {
            // Its session file was read just now: the next read follows output.
            let session = (self.captures).then_some((saved.session, FirstRead::AfterOutput));
            agent.follow(FIRST_RUN, left, self.reporter, session);
        }
        Ok(Installed {
            agent,
            status,
            events: self.events,
        })
    }
}
