//! Observe when the receiving daemon publishes a turn as done (DAPI-19).

use std::collections::{HashMap, HashSet};
use std::net::Shutdown;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, ensure};
use facade_base::api_v1::daemon::{AgentInfo, AgentState, AgentsChange, AgentsTopic, NoArgs};
use facade_base::api_v1::daemon_client::DaemonClient;
use facade_base::paths::{ClientSocket, active_installation_home, daemon_socket_for};
use facade_base::time::{iso_now, parse_iso_time};
use serde::{Deserialize, Serialize};

use super::ledger::{AgentRoot, Baton};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Observation {
    pub agent: String,
    pub state: AgentState,
    pub at: String,
    pub submission_at: Option<String>,
    pub baton: Option<Baton>,
}

impl Observation {
    fn from_agent(info: AgentInfo, tag: &str) -> Self {
        let baton = info.said.as_ref().and_then(|said| {
            Baton::parse(&said.text, tag).or_else(|| {
                let (_, suffix) = said
                    .text
                    .strip_prefix("📨 Message ")?
                    .rsplit_once(" Baton ")?;
                Baton::parse(&format!("Baton {suffix}"), tag)
            })
        });
        Self {
            agent: info.reference.agent_id,
            state: info.state,
            at: iso_now(),
            submission_at: info.said.map(|said| said.at),
            baton,
        }
    }
}

pub(super) struct Watch {
    socket: ClientSocket,
    reader: Option<JoinHandle<()>>,
    events: Receiver<Result<Observation, String>>,
}

impl Watch {
    pub fn start(home: &Path, machine: &str, agents: &[AgentRoot], tag: &str) -> Result<Self> {
        let active = active_installation_home(home);
        let socket = daemon_socket_for(active.as_deref().unwrap_or(home))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut client = DaemonClient::connect(&socket, deadline, &mut |_| true)?
            .context("open the receiving daemon's agent subscription")?;
        ensure!(
            client.hello_result.machine_id == machine,
            "agent subscription opened a different test daemon"
        );
        client
            .writer
            .set_read_timeout(Some(Duration::from_secs(5)))?;
        let (watch, _) = client.watch::<AgentsTopic>(NoArgs {})?;
        client.writer.set_read_timeout(None)?;
        let socket = client.writer.try_clone()?;
        let members: HashSet<_> = agents.iter().map(|agent| agent.id.clone()).collect();
        let machine = machine.to_owned();
        let tag = tag.to_owned();
        let (send, events) = mpsc::channel();
        let reader = thread::Builder::new()
            .name("relay-agent-watch".into())
            .spawn(move || {
                let mut seen = HashMap::new();
                loop {
                    match client.next_change::<AgentsTopic>(watch) {
                        Ok(Some(AgentsChange::Updated { agent }))
                            if agent.reference.machine_id == machine
                                && members.contains(&agent.reference.agent_id) =>
                        {
                            let state = Observation::from_agent(*agent, &tag);
                            let key = (state.state, state.submission_at.clone());
                            if seen.get(&state.agent) != Some(&key) {
                                seen.insert(state.agent.clone(), key);
                                if send.send(Ok(state)).is_err() {
                                    return;
                                }
                            }
                        }
                        Ok(Some(_)) => {}
                        Ok(None) => {
                            let _ = send
                                .send(Err("receiving daemon ended its agent subscription".into()));
                            return;
                        }
                        Err(error) => {
                            let _ = send.send(Err(format!("agent subscription: {error:#}")));
                            return;
                        }
                    }
                }
            })?;
        Ok(Self {
            socket,
            reader: Some(reader),
            events,
        })
    }

    pub fn drain(&self) -> impl Iterator<Item = Result<Observation, String>> + '_ {
        self.events.try_iter()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

/// The observed work and completion of one submitted input. A coalesced or interrupted turn
/// cannot establish the boundary between waiting for the CLI and delivering into its input.
#[derive(Default)]
pub(super) struct Turn {
    working: Option<SystemTime>,
    finished: Option<SystemTime>,
    submission: Option<SystemTime>,
    interrupted: bool,
}

impl Turn {
    pub fn observe(&mut self, observation: Observation) {
        let (Some(at), Some(submitted)) = (
            parse_iso_time(&observation.at),
            observation
                .submission_at
                .as_deref()
                .and_then(parse_iso_time),
        ) else {
            return;
        };
        if at < submitted || self.submission.is_some_and(|prior| prior != submitted) {
            self.interrupted = true;
        }
        self.submission = Some(submitted);
        match observation.state {
            AgentState::Working => {
                self.interrupted |= self.finished.is_some();
                self.working.get_or_insert(at);
            }
            AgentState::Idle | AgentState::JustDone => {
                if self.working.is_some_and(|work| work < at) {
                    self.finished.get_or_insert(at);
                }
            }
            _ => self.interrupted |= self.working.is_some(),
        }
    }

    pub fn ready(&self) -> Option<SystemTime> {
        self.finished.filter(|_| !self.interrupted)
    }
}
