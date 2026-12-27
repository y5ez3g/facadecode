//! LIFE-10 to LIFE-12: the daemon that holds a run owns its accepted stop.

mod batch;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use facade_base::api_v1::daemon::Caller;
use facade_base::model::agent::{ManagedAgent, Stopper};
use facade_base::model::error::{ErrorBody, Reason};

use crate::lifecycle::{Work, WorkGuard};
use crate::operations::agent_stopped;
use crate::service::agent_label_of;
use crate::startup_slots::StartupSlots;
use crate::{Cancel, Daemon, effect_time_left, log};
use facade_kernel::runtime::agent::{AgentHandle, StopAnswer, StopTicket, StoppedRun};

/// LIFE-15: who asks for a stop, as the run's state keeps it.
fn stopper(caller: &Caller) -> Stopper {
    match caller {
        Caller::Agent { agent, .. } => Stopper::agent(&crate::api::agent_ref(agent.clone())),
        Caller::Terminal { .. } => Stopper::CommandLine,
        Caller::Ide { .. } => Stopper::VsCode,
    }
}

struct StopJob {
    agent: AgentHandle,
    caller: Option<Caller>,
    ticket: Arc<StopTicket>,
    _work: WorkGuard,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<StopJob>,
    dispatching: bool,
}

pub(crate) struct StopQueue {
    queue: Mutex<Queue>,
    slots: Arc<StartupSlots>,
}

impl StopQueue {
    pub(crate) fn new() -> Self {
        Self {
            queue: Mutex::default(),
            slots: StartupSlots::for_stops(),
        }
    }

    fn push(&self, job: StopJob) -> bool {
        let mut queue = self.queue.lock().unwrap();
        queue.jobs.push_back(job);
        !std::mem::replace(&mut queue.dispatching, true)
    }

    fn next(&self) -> Option<StopJob> {
        let mut queue = self.queue.lock().unwrap();
        if let Some(job) = queue.jobs.pop_front() {
            return Some(job);
        }
        queue.dispatching = false;
        None
    }
}

impl Daemon {
    /// DAPI-21: Admission is synchronous. Once it succeeds, the caller only owns its wait.
    pub(crate) fn accept_stop(
        self: &Arc<Self>,
        agent: &AgentHandle,
        caller: Option<&Caller>,
        cancel: &Cancel,
        deadline: Option<Instant>,
    ) -> Result<(Arc<StopTicket>, ManagedAgent), ErrorBody> {
        crate::gate_for_test("before-stop-run");
        effect_time_left(deadline)?;
        if cancel.is_requested() {
            return Err(ErrorBody::new(
                Reason::Cancelled,
                "The stop was cancelled before execution",
            ));
        }
        if agent.is_closed() {
            return Err(agent_stopped(agent.id()));
        }
        let work = self.lifecycle.begin(Work::Stop).ok_or_else(|| {
            ErrorBody::new(Reason::Unavailable, "Facade Framework is shutting down")
        })?;
        let Some((ticket, accepted, new)) = agent.accept_stop(caller.map(stopper), &self.changes)
        else {
            let address = self.agent_address(&agent.info().reference())?;
            return Err(ErrorBody::new(
                Reason::Ended,
                format!("{address} has already stopped"),
            ));
        };
        if !new {
            if let Some(Err(error)) = ticket.answer() {
                return Err(error);
            }
            return Ok((ticket, accepted));
        }
        let job = StopJob {
            agent: agent.clone(),
            caller: caller.cloned(),
            ticket: ticket.clone(),
            _work: work,
        };
        if self.stops.push(job) {
            tokio::spawn(self.clone().dispatch_stops());
        }
        Ok((ticket, accepted))
    }

    async fn dispatch_stops(self: Arc<Self>) {
        // LIFE-12: A single dispatcher admits work in queue order. Each task owns its permit.
        while let Some(job) = self.stops.next() {
            if let Some(ended) = self.queued_exit(&job) {
                job.agent.finish_stop(&job.ticket, &self.changes);
                job.ticket.settle(Ok(ended));
                continue;
            }
            let slot = self.stops.slots.acquire_stop().await;
            let daemon = self.clone();
            tokio::spawn(async move {
                let _slot = slot;
                let result = daemon.execute_stop(&job).await;
                if let Err(error) = &result {
                    log(
                        "warn",
                        &format!("stop for #{} failed: {}", job.agent.id(), error.message),
                    );
                }
                job.ticket.settle(result);
                job.agent.finish_stop(&job.ticket, &daemon.changes);
            });
        }
    }

    async fn execute_stop(self: &Arc<Self>, job: &StopJob) -> StopAnswer {
        let _changing = job.agent.lock_run_change().await;
        if let Some(ended) = self.queued_exit(job) {
            return Ok(ended);
        }
        if job.agent.run() != job.ticket.run {
            return Err(agent_stopped(job.agent.id()));
        }
        let result = self
            .stop_run(&job.agent, job.ticket.stopper.clone())
            .await
            .map_err(|error| self.with_agent_error(&job.agent, error))?;
        if !result.already_ended
            && let Some(caller) = &job.caller
        {
            log(
                "info",
                &format!(
                    "#{} stopped #{}",
                    crate::service::sender_from(caller, None).from,
                    job.agent.id()
                ),
            );
        }
        Ok(StoppedRun {
            exit: result.exit,
            label: self.agent_label(&job.agent),
        })
    }

    fn queued_exit(&self, job: &StopJob) -> Option<StoppedRun> {
        let record = job.ticket.ended()?;
        let exit = record.exit.clone().expect("the queued run ended");
        let label = self
            .agent_address(&record.reference())
            .map(|address| agent_label_of(record.clone(), address, job.agent.rule().is_some()));
        Some(StoppedRun { exit, label })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use facade_base::api_v1::daemon::ConnectedMachine;
    use facade_base::api_v1::{encode_line, keeper};
    use facade_base::model::agent::{
        AgentState, AgentsUpdate, HowEnded, ManagedAgentState, ToolsReason, ToolsState,
    };
    use facade_base::process::{ProcessExit, ProcessState};
    use facade_base::programs::Held;
    use facade_base::terminal::{TestCli, test_terminal};
    use facade_base::test_support::TestFolder;
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    use tokio::sync::{broadcast, mpsc, oneshot};
    use tokio::time::timeout;

    use super::*;
    use crate::network::Network;
    use crate::store::Store;
    use facade_kernel::runtime::agent::{
        self, ActorStart, AgentCommand, Kept, MAX_QUEUED_COMMANDS, ScreenStart, StateStart,
    };
    use facade_kernel::runtime::runs::{Runs, ToolsGiven};

    const MACHINE: &str = "e0dc2812-46d1-4cf2-82d2-e4940b1ef844";
    const FIVE_SECONDS: Duration = Duration::from_secs(5);

    /// A daemon over an empty store, with no process and no background task started.
    fn daemon(folder: &Path) -> Arc<Daemon> {
        // The kernel finds an agent's CLI among those a test installs here.
        crate::catalog::catalog();
        let machine = ConnectedMachine {
            machine_id: MACHINE.into(),
            boot_id: facade_base::model::machine::new_boot_id(),
            name: "keeper-fixture".into(),
            build: facade_base::build_id(),
            ssh_cleans_processes: None,
        };
        let program = folder.join("facade-fixture");
        std::fs::write(&program, []).unwrap();
        let held = Arc::new(Held::open(&program, "fixture").unwrap());
        Arc::new(Daemon::new(
            folder,
            Store::in_memory(),
            MACHINE.into(),
            Network::new(machine, None, mpsc::unbounded_channel().0),
            Runs::new(folder, held, mpsc::unbounded_channel().0),
        ))
    }

    /// Agent #a1 Pixel, a Claude Code at its empty input, with the CLI's end of its terminal.
    fn pixel(daemon: &Daemon, folder: &Path, tools: ToolsGiven) -> (AgentHandle, TestCli) {
        let (master, mut cli) = test_terminal(80, 24).unwrap();
        let border = "─".repeat(80);
        let input = format!("\x1b[?2004h\x1b[2J\x1b[H{border}\r\n❯\u{a0}\r\n{border}\x1b[2;3H");
        cli.write_output(input.as_bytes()).unwrap();
        let screen = folder.join("screens").join("a1");
        let (tx, rx) = mpsc::channel(MAX_QUEUED_COMMANDS);
        let start = ActorStart {
            info: crate::records::tests::agent("a1", "Pixel", None, "a1", true),
            master: Some(master),
            screen: ScreenStart::New(screen.clone()),
            untouched_input: true,
            colors: Default::default(),
            rule: Some("claude".into()),
            captures: false,
            launch_command: None,
            deliveries: Arc::new(daemon.messages.delivery_handle()),
            observed_loss: false,
            state: StateStart {
                trust_note: None,
                tools_config: None,
                file: agent::state_file(&screen),
                kept: Kept::new_run(tools),
                keeper_stopping: false,
                started: tokio::time::Instant::now(),
                process: None,
                start_slot: None,
            },
        };
        let changes = broadcast::channel(16).0;
        (agent::spawn(start, rx, tx, changes).unwrap(), cli)
    }

    async fn ask<T>(
        agent: &AgentHandle,
        command: impl FnOnce(oneshot::Sender<T>) -> AgentCommand,
    ) -> T {
        let (reply, answered) = oneshot::channel();
        agent.mailbox().send(command(reply)).await.unwrap();
        answered.await.unwrap()
    }

    async fn rename(agent: &AgentHandle, name: &str) {
        let name = name.to_owned();
        ask(agent, |reply| AgentCommand::Rename { name, reply }).await;
    }

    async fn reads_tools(agent: &AgentHandle, state: ToolsState) {
        timeout(FIVE_SECONDS, async {
            while agent.info().tools_state != state {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the actor publishes the tools reading");
    }

    async fn keeper_stop_and_relay_loss(refused: bool, disconnect_before_reply: bool) {
        let folder = TestFolder::new("keeper-stop-and-relay-loss");
        let daemon = daemon(&folder);
        let (agent, _cli) = pixel(&daemon, &folder, ToolsGiven::Injected);
        let mut relay = Some(agent.tools_connected());
        reads_tools(&agent, ToolsState::Available).await;

        let (master, _kept_cli) = test_terminal(80, 24).unwrap();
        let mut keeper = daemon
            .runs
            .test_stop_connection(agent.id(), agent.run(), master)
            .await;
        // DAPI-13, DAPI-19: the stop's admission and its failure each publish the agent at once.
        let mut published = daemon.changes.subscribe();
        let stopped = tokio::spawn({
            let (daemon, agent) = (daemon.clone(), agent.clone());
            async move {
                let caller = Caller::Terminal {
                    machine_id: MACHINE.into(),
                };
                daemon
                    .accept_stop(&agent, Some(&caller), &Cancel::default(), None)?
                    .0
                    .wait()
                    .await
            }
        });
        let mut request = String::new();
        timeout(FIVE_SECONDS, keeper.read_line(&mut request))
            .await
            .expect("the keeper receives the stop")
            .unwrap();
        let request: Value = serde_json::from_str(&request).unwrap();
        assert_eq!(request["method"], keeper::methods::CALL);
        assert_eq!(request["params"]["op"], "agent.stop");
        assert!(agent.stop_projection().1);
        let Ok(AgentsUpdate::Updated { agent: stopping }) = published.try_recv() else {
            panic!("the accepted stop is published before the keeper is asked");
        };
        assert_eq!(
            (stopping.process, stopping.state),
            (ProcessState::Ended, ManagedAgentState::Ended)
        );
        assert_eq!(
            stopping.state_detail.and_then(|detail| detail.how),
            Some(HowEnded::Stopped)
        );
        assert!(stopping.exit.is_none());
        if disconnect_before_reply {
            drop(relay.take());
            assert!(agent.holds_tools_to_the_end());
        }
        let _refusing_peer = if refused {
            let error =
                crate::api::project_error(ErrorBody::refused("the keeper refused the stop"));
            let reply = json!({"jsonrpc": "2.0", "id": request["id"], "error": error});
            keeper
                .get_mut()
                .write_all(&encode_line(&reply))
                .await
                .unwrap();
            Some(keeper)
        } else {
            drop(keeper);
            None
        };
        let error = stopped.await.unwrap().expect_err("the stop failed");
        let Ok(Ok(AgentsUpdate::Updated { agent: restored })) =
            timeout(FIVE_SECONDS, published.recv()).await
        else {
            panic!("LIFE-12: the failed stop publishes the running agent again");
        };
        assert_eq!(restored.process, ProcessState::Running);
        assert_ne!(restored.state, ManagedAgentState::Ended);
        let (record, stop_pending) = agent.stop_projection();
        assert!(
            !stop_pending,
            "DAPI-13: a failed stop makes the run visible again"
        );
        assert_eq!(record.process, ProcessState::Running);
        drop(relay);
        if refused {
            assert_eq!(error.data.reason, Reason::Refused);
            reads_tools(&agent, ToolsState::Unavailable).await;
            let info = agent.info();
            assert_eq!(info.state, ManagedAgentState::Error);
            assert_eq!(info.tools_reason, Some(ToolsReason::Disconnected));
        } else {
            assert_eq!(error.data.reason, Reason::Unavailable);
            assert!(agent.holds_tools_to_the_end());
            assert_eq!(agent.info().tools_state, ToolsState::Available);
        }
        ask(&agent, |reply| AgentCommand::Remove { reply }).await;
    }

    /// DAPI-13, START-46: A refusal restores visibility and the actual reading of the live run.
    #[tokio::test]
    async fn start_46_a_keeper_refusal_releases_the_previous_tools_reading() {
        keeper_stop_and_relay_loss(true, false).await;
        keeper_stop_and_relay_loss(true, true).await;
    }

    /// START-46: The keeper may already be ending the CLI when its connection drops.
    #[tokio::test]
    async fn start_46_an_unconfirmed_stop_keeps_the_previous_tools_reading() {
        keeper_stop_and_relay_loss(false, false).await;
    }

    /// DAPI-21: Repeated waits share the queued run's natural exit, even after a new run is installed.
    #[tokio::test]
    async fn dapi_21_a_queued_natural_exit_keeps_its_label_through_resume() {
        let folder = TestFolder::new("queued-stop-exit");
        let daemon = daemon(&folder);
        let mut permits = Vec::new();
        for _ in 0..32 {
            permits.push(daemon.stops.slots.acquire_stop().await);
        }
        let (agent, _cli) = pixel(&daemon, &folder, ToolsGiven::NotInjected);
        let accept = || daemon.accept_stop(&agent, None, &Cancel::default(), None);
        let (ticket, accepted) = accept().unwrap();
        let (repeated, _) = accept().unwrap();
        assert_eq!(accepted.name, "Pixel");
        assert!(Arc::ptr_eq(&ticket, &repeated));
        tokio::task::yield_now().await;

        rename(&agent, "Renamed before exit").await;
        let exit = ProcessExit {
            code: Some(23),
            signal: None,
            reason: None,
            at: "2026-11-10T00:00:00.000Z".into(),
        };
        let ended = AgentCommand::ProcessExited {
            run: ticket.run,
            exit: exit.clone(),
            stopped: false,
            stopped_by: None,
        };
        agent.mailbox().send(ended).await.unwrap();
        timeout(FIVE_SECONDS, agent.settled().wait_for(|settled| *settled))
            .await
            .unwrap()
            .unwrap();
        let next_run = ticket.run + 1;
        let (master, _next_cli) = test_terminal(80, 24).unwrap();
        ask(&agent, |reply| AgentCommand::PrepareRestart {
            run: next_run,
            cols: 80,
            rows: 24,
            reply,
        })
        .await;
        ask(&agent, |reply| AgentCommand::InstallRun {
            run: next_run,
            master,
            pid: 4242,
            birth: None,
            started: tokio::time::Instant::now(),
            start_slot: None,
            captures: false,
            launch_command: None,
            tools: ToolsGiven::NotInjected,
            tools_config: None,
            colors: None,
            allow_auto_trust: false,
            trust_note: None,
            reply,
        })
        .await;
        rename(&agent, "Replacement run").await;

        assert!(ticket.pending());
        drop(permits);
        for waiting in [ticket, repeated] {
            let stopped = timeout(FIVE_SECONDS, waiting.wait())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(stopped.exit, exit);
            let label = stopped.label.unwrap();
            assert_eq!(label.name, "Renamed before exit");
            assert_eq!(label.state, AgentState::Ended);
        }
        let (run, record) = agent.installed_record();
        assert_eq!(run, next_run);
        assert_eq!(record.name, "Replacement run");
        assert_eq!(record.process, ProcessState::Running);
        ask(&agent, |reply| AgentCommand::Remove { reply }).await;
    }
}
