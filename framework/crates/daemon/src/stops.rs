//! LIFE-10 to LIFE-12: the daemon that holds a run owns its accepted stop.

mod batch;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use facade_base::api_v1::daemon::Caller;
use facade_base::model::agent::{ManagedAgent, Stopper};
use facade_base::model::error::{ErrorBody, Reason};

use facade_kernel::runtime::agent_stopped;

use crate::agents::{AgentHandle, StopAnswer, StopTicket, StoppedRun};
use crate::lifecycle::{Work, WorkGuard};
use crate::service::agent_label_of;
use crate::startup_slots::StartupSlots;
use crate::{Cancel, Daemon, effect_time_left, log};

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
        if job.agent.run() != Some(job.ticket.run) {
            return Err(agent_stopped(job.agent.id()));
        }
        let stopper = job.ticket.stopper.clone();
        let by_creator = (job.agent.info().creator_ref())
            .is_some_and(|creator| stopper.as_ref().and_then(Stopper::agent_ref) == Some(creator));
        let stopped = (job.agent.runs()?)
            .stop(job.ticket.run, stopper, by_creator)
            .await
            .map_err(|error| self.with_agent_error(&job.agent, error))?;
        if !stopped.already_ended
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
            exit: stopped.exit,
            label: self.agent_label(&job.agent),
        })
    }

    fn queued_exit(&self, job: &StopJob) -> Option<StoppedRun> {
        let record = job.agent.ended_before(&job.ticket)?;
        let exit = record.exit.clone().expect("the queued run ended");
        let label = self
            .agent_address(&record.reference())
            .map(|address| agent_label_of(record, address, job.agent.rule().is_some()));
        Some(StoppedRun { exit, label })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use facade_base::api_v1::{encode_line, keeper};
    use facade_base::model::agent::{
        AgentState, AgentsUpdate, HowEnded, ManagedAgentState, ToolsReason, ToolsState,
    };
    use facade_base::process::ProcessState;
    use facade_base::terminal::test_terminal;
    use facade_base::test_support::TestFolder;
    use facade_kernel::runtime::ToolsStage;
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    use tokio::time::timeout;

    use super::*;
    use crate::agents::tests::{FIVE_SECONDS, MACHINE, daemon, exit_with, pixel, run_over};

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
        let daemon = daemon(&folder).await;
        let (agent, _cli) = pixel(&daemon, None, true).await;
        let runs = agent.runs().unwrap();
        let mut relay = runs.tools_connected(runs.run(), ToolsStage::Listed);
        assert!(relay.is_some());
        reads_tools(&agent, ToolsState::Available).await;

        let mut keeper = daemon.runtime.connect_test_keeper().await;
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
        // What the run itself reports is published too, before the stop as running.
        let stopping = loop {
            let Ok(AgentsUpdate::Updated { agent }) = published.try_recv() else {
                panic!("the accepted stop is published before the keeper is asked");
            };
            if agent.process == ProcessState::Ended {
                break agent;
            }
        };
        assert_eq!(stopping.state, ManagedAgentState::Ended);
        assert_eq!(
            stopping.state_detail.and_then(|detail| detail.how),
            Some(HowEnded::Stopped)
        );
        assert!(stopping.exit.is_none());
        if disconnect_before_reply {
            drop(relay.take());
            assert!(runs.holds_tools_to_the_end());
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
        let restored = timeout(FIVE_SECONDS, async {
            loop {
                let Ok(AgentsUpdate::Updated { agent }) = published.recv().await else {
                    panic!("the agent stays listed");
                };
                if agent.process == ProcessState::Running {
                    break agent;
                }
            }
        })
        .await
        .expect("LIFE-12: the failed stop publishes the running agent again");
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
            assert!(runs.holds_tools_to_the_end());
            assert_eq!(agent.info().tools_state, ToolsState::Available);
        }
        runs.remove().await;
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
        let daemon = daemon(&folder).await;
        let mut permits = Vec::new();
        for _ in 0..32 {
            permits.push(daemon.stops.slots.acquire_stop().await);
        }
        let (agent, _cli) = pixel(&daemon, None, false).await;
        let accept = || daemon.accept_stop(&agent, None, &Cancel::default(), None);
        let (ticket, accepted) = accept().unwrap();
        let (repeated, _) = accept().unwrap();
        assert_eq!(accepted.name, "Pixel");
        assert!(Arc::ptr_eq(&ticket, &repeated));
        tokio::task::yield_now().await;

        agent.rename("Renamed before exit".into(), &daemon.changes);
        let exit = exit_with(23);
        daemon.runtime.report_exit("a1", exit.clone());
        run_over(&agent).await;
        let runs = agent.runs().unwrap();
        let (master, _next_cli) = test_terminal(80, 24).unwrap();
        let resumed = runs.resume_on(false, master).await.unwrap();
        let (_, events, _) = resumed.install().await.unwrap();
        daemon.follow_run(agent.clone(), events, false);
        let next_run = runs.run();
        assert_ne!(next_run, ticket.run);
        agent.rename("Replacement run".into(), &daemon.changes);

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
        assert_eq!(run, Some(next_run));
        assert_eq!(record.name, "Replacement run");
        assert_eq!(record.process, ProcessState::Running);
        runs.remove().await;
    }
}
