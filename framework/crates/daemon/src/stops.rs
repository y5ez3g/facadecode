//! LIFE-10 to LIFE-12: the daemon that holds a run owns its accepted stop.

mod batch;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use facade_base::api_v1::daemon::Caller;
use facade_base::model::agent::{AgentLabel, ManagedAgent, Stopper};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::process::ProcessExit;
use tokio::sync::watch;

use crate::agent::AgentHandle;
use crate::lifecycle::{Work, WorkGuard};
use crate::operations::agent_stopped;
use crate::service::agent_label_of;
use crate::startup_slots::StartupSlots;
use crate::{Cancel, Daemon, effect_time_left, log};

type StopAnswer = Result<StoppedRun, ErrorBody>;

#[derive(Clone, Debug)]
pub(crate) struct StoppedRun {
    pub(crate) exit: ProcessExit,
    // A caller removing the agent needs the exit even if the address cannot be projected.
    pub(crate) label: Result<AgentLabel, ErrorBody>,
}

pub(crate) struct StopTicket {
    pub(crate) run: u64,
    /// LIFE-15: who asked for the stop, for the run's state.
    pub(crate) stopper: Option<Stopper>,
    // The actor can record a queued run's exit and then install a different run.
    ended: OnceLock<ManagedAgent>,
    reply: watch::Sender<Option<StopAnswer>>,
}

impl StopTicket {
    pub(crate) fn new(run: u64, stopper: Option<Stopper>) -> Self {
        Self {
            run,
            stopper,
            ended: OnceLock::new(),
            reply: watch::channel(None).0,
        }
    }

    pub(crate) fn record_exit(&self, record: &ManagedAgent) {
        self.ended.get_or_init(|| record.clone());
    }

    pub(crate) fn pending(&self) -> bool {
        self.reply.borrow().is_none()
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

    #[cfg(test)]
    pub(crate) fn slots_for_test(&self) -> &Arc<StartupSlots> {
        &self.slots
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
            if let Some(Err(error)) = ticket.reply.borrow().as_ref() {
                return Err(error.clone());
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
                job.ticket.reply.send_replace(Some(Ok(ended)));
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
                job.ticket.reply.send_replace(Some(result));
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
        let record = job.ticket.ended.get()?;
        let exit = record.exit.clone().expect("the queued run ended");
        let label = self
            .agent_address(&record.reference())
            .map(|address| agent_label_of(record.clone(), address, job.agent.rule().is_some()));
        Some(StoppedRun { exit, label })
    }
}
