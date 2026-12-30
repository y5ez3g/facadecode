//! Observe when the receiving daemon publishes a turn as done (DAPI-19).

use std::collections::{HashMap, HashSet};
use std::net::Shutdown;
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use facade_base::api_v1::daemon_client::DaemonClient;
use facade_base::api_v1::{
    NoArgs,
    daemon::{AgentInfo, AgentsChange, AgentsTopic},
};
use facade_base::model::agent::AgentState;
use facade_base::paths::daemon_socket_for;
use facade_base::service::active_installation_home;
use facade_base::sockets::ClientSocket;
use facade_base::time::{iso_now, iso_time, parse_iso_time};
use serde::{Deserialize, Serialize};

use super::ledger::{AgentRoot, Baton};

/// A recorded UTC time represents a half-open interval at the writer's resolution.
/// Keep the fraction in Duration so even sub-100 ns digits survive on Windows.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Timestamp {
    lower: Duration,
    precision: Duration,
}

impl Timestamp {
    pub fn parse(text: &str) -> Option<Self> {
        if let Some(at) = parse_iso_time(text) {
            return Some(Self::millisecond(at));
        }
        let utc = text
            .strip_suffix('Z')
            .or_else(|| text.strip_suffix("+00:00"))?;
        let (whole, fraction) = match utc.split_once('.') {
            Some((whole, fraction)) if !fraction.is_empty() => (whole, fraction),
            Some(_) => return None,
            None => (utc, ""),
        };
        if fraction.len() > 9 || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let precision = Duration::from_nanos(10u64.pow((9 - fraction.len()) as u32));
        let seconds = parse_iso_time(&format!("{whole}.000Z"))?
            .duration_since(UNIX_EPOCH)
            .ok()?;
        let nanos = format!("{fraction:0<9}").parse().ok()?;
        Some(Self {
            lower: seconds + Duration::from_nanos(nanos),
            precision,
        })
    }

    pub fn millisecond(at: SystemTime) -> Self {
        Self {
            lower: at.duration_since(UNIX_EPOCH).unwrap_or_default(),
            precision: Duration::from_millis(1),
        }
    }

    pub fn precedes(self, next: Self) -> bool {
        self.precedes_by(next, Duration::ZERO)
    }

    pub fn precedes_by(self, next: Self, gap: Duration) -> bool {
        (self.lower + self.precision)
            .checked_add(gap)
            .is_some_and(|after_gap| after_gap <= next.lower)
    }

    pub fn bounds_ms_since(self, start: Self) -> [f64; 2] {
        [
            signed_ms(self.lower, start.lower + start.precision),
            signed_ms(self.lower + self.precision, start.lower),
        ]
    }

    pub fn midpoint_ms_since(self, start: Self) -> f64 {
        signed_ms(self.lower, start.lower) + signed_ms(self.precision, start.precision) / 2.0
    }

    pub fn precision_ns(self) -> u128 {
        self.precision.as_nanos()
    }

    pub fn lower_iso(self) -> String {
        let mut at = iso_time(UNIX_EPOCH + self.lower);
        let rest = self.lower.subsec_nanos() % 1_000_000;
        if rest != 0 {
            at.insert_str(at.len() - 1, &format!("{rest:06}"));
        }
        at
    }
}

fn signed_ms(end: Duration, start: Duration) -> f64 {
    let millis = end.abs_diff(start).as_secs_f64() * 1000.0;
    if end < start { -millis } else { millis }
}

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
