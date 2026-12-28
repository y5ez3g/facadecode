//! The connected machines' contributions to this home's editor agent views.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use facade_base::address::format_agent_address;
use facade_base::api_v1::{
    self, Topic,
    daemon::{
        self as wire, AgentInfo, AgentMachineState, AgentSyncState, AgentsChange, AgentsSnapshot,
    },
};
use facade_base::model::error::Reason;
use facade_base::model::machine::{MachineResponseState, MachineStateRow};
use tokio::task::AbortHandle;

use crate::Daemon;
use crate::network::connections::RequestFailure;
use crate::network::machines::{identities, machine_address_part};
use crate::records::api;
use crate::records::api::decode_value;

#[derive(Default)]
pub(crate) struct RemoteAgents(BTreeMap<String, Source>);

impl RemoteAgents {
    /// Returns the names of running agents in the lists already received from connected machines
    /// (LIFE-9).
    pub(crate) fn running_names(&self) -> Vec<String> {
        self.0
            .values()
            .flat_map(|source| source.agents.values())
            .filter(|agent| agent.process == wire::ProcessState::Running)
            .map(|agent| agent.name.clone())
            .collect()
    }
}

struct Source {
    route: Option<(String, Vec<String>)>,
    generation: u64,
    row: MachineStateRow,
    selector: String,
    agents: BTreeMap<String, AgentInfo>,
    task: Option<AbortHandle>,
}

impl Source {
    fn view(&self) -> AgentMachineState {
        let state = match self.row.state {
            MachineResponseState::Responded => AgentSyncState::Synced,
            MachineResponseState::Waiting => AgentSyncState::Pending,
            _ => AgentSyncState::Unreachable,
        };
        AgentMachineState {
            state,
            machine_id: self.row.machine_id.clone(),
            agents: (self.row.state == MachineResponseState::Responded)
                .then(|| self.agents.values().cloned().collect()),
        }
    }

    fn reset(&mut self, state: MachineResponseState, received_at: Option<SystemTime>) {
        self.route = None;
        self.generation += 1;
        self.row.observe(state, received_at);
        self.agents.clear();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl Daemon {
    /// Returns the names of running agents in the lists already received from connected machines
    /// (LIFE-9).
    pub(crate) fn running_names(&self) -> Vec<String> {
        self.remote_agents.lock().unwrap().running_names()
    }

    pub(crate) fn remote_agent_states(&self) -> Vec<AgentMachineState> {
        self.remote_agents
            .lock()
            .unwrap()
            .0
            .values()
            .map(Source::view)
            .collect()
    }

    /// DAPI-19. Updates cached addresses even when the subscription's route stays the same.
    pub(crate) fn follow_remote_agents(self: &Arc<Self>, machines: &[wire::MachineInfo]) {
        let visible = identities(machines);
        let mut view = self.remote_agents.lock().unwrap();
        for (id, source) in view.0.iter_mut() {
            if !source.row.unreachable
                && !machines
                    .iter()
                    .any(|row| &row.machine_id == id && row.route.is_some())
            {
                source.reset(MachineResponseState::Unreachable, None);
                let _ = self.remote_changes.send(AgentsChange::SyncUpdated {
                    machine: source.view(),
                });
            }
        }
        for row in machines
            .iter()
            .filter(|row| row.machine_id != self.records.machine_id())
        {
            let id = &row.machine_id;
            let route = row.boot_id.clone().zip(row.route.clone());
            let Some(route) = route else { continue };
            let Ok(selector) = machine_address_part(id, &visible) else {
                continue;
            };
            let source = view.0.entry(id.clone()).or_insert_with(|| Source {
                route: None,
                generation: 0,
                row: MachineStateRow {
                    machine_id: row.machine_id.clone(),
                    name: row.name.clone(),
                    build: row.build.clone(),
                    state: MachineResponseState::Waiting,
                    unreachable: false,
                    responded_at: None,
                },
                selector: selector.clone(),
                agents: BTreeMap::new(),
                task: None,
            });
            source.row.name.clone_from(&row.name);
            source.row.build.clone_from(&row.build);
            if source.route.as_ref() != Some(&route) {
                source.selector = selector;
                self.start_remote_agent_watch(route, source);
            } else if source.selector != selector {
                source.selector = selector;
                for agent in source.agents.values_mut() {
                    agent.address =
                        format_agent_address(&agent.reference.agent_id, &source.selector);
                }
                if !source.agents.is_empty() {
                    let _ = self.remote_changes.send(AgentsChange::SyncUpdated {
                        machine: source.view(),
                    });
                }
            }
        }
    }

    fn start_remote_agent_watch(
        self: &Arc<Self>,
        route: (String, Vec<String>),
        source: &mut Source,
    ) {
        source.reset(MachineResponseState::Waiting, None);
        source.route = Some(route);
        let _ = self.remote_changes.send(AgentsChange::SyncUpdated {
            machine: source.view(),
        });
        let generation = source.generation;
        let daemon = self.clone();
        let id = source.row.machine_id.clone();
        source.task = Some(
            tokio::spawn(async move {
                let (state, received_at, retry) =
                    match daemon.watch_remote_agents(&id, generation).await {
                        Ok(()) => (MachineResponseState::Unreachable, None, true),
                        Err(failure) => {
                            let (state, received_at) = failure.observation();
                            let error = api::received_error(failure.into());
                            crate::records::log("warn", &error.message);
                            let retry =
                                matches!(error.data.reason, Reason::Unavailable | Reason::Internal);
                            (state, received_at, retry)
                        }
                    };
                let disconnected_generation = {
                    let mut view = daemon.remote_agents.lock().unwrap();
                    let Some(source) = view
                        .0
                        .get_mut(&id)
                        .filter(|source| source.generation == generation)
                    else {
                        return;
                    };
                    source.task.take();
                    source.reset(state, received_at);
                    let _ = daemon.remote_changes.send(AgentsChange::SyncUpdated {
                        machine: source.view(),
                    });
                    source.generation
                };
                if retry {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    daemon.retry_remote_agent_watch(&id, disconnected_generation);
                }
            })
            .abort_handle(),
        );
    }

    /// Only the disconnected generation can reclaim this machine's watch after the delay.
    fn retry_remote_agent_watch(self: &Arc<Self>, id: &str, disconnected_generation: u64) {
        let machines = self.network.machines();
        let Some(machine) = machines.iter().find(|row| row.machine_id == id) else {
            return;
        };
        let Some(route) = machine.boot_id.clone().zip(machine.route.clone()) else {
            return;
        };
        let Ok(selector) = machine_address_part(id, &identities(&machines)) else {
            return;
        };
        let mut view = self.remote_agents.lock().unwrap();
        if let Some(source) = view
            .0
            .get_mut(id)
            .filter(|source| source.generation == disconnected_generation)
        {
            source.row.name.clone_from(&machine.name);
            source.row.build.clone_from(&machine.build);
            source.selector = selector;
            self.start_remote_agent_watch(route, source);
        }
    }

    async fn watch_remote_agents(
        &self,
        machine_id: &str,
        generation: u64,
    ) -> Result<(), RequestFailure> {
        let watch = wire::ForwardParams {
            route: Vec::new(),
            caller: wire::Caller::Terminal {
                machine_id: self.records.machine_id().to_owned(),
            },
            request: wire::ForwardRequest::Watch(wire::WatchParams {
                topic: wire::AgentsTopic::NAME.to_string(),
                args: api::value_of(api_v1::NoArgs {}),
            }),
            time_left_ms: None,
            from_name: None,
            start_result: None,
        };
        let mut subscription = self
            .network
            .watch_with_receipt(machine_id, watch, None)
            .await?;
        facade_base::perf_mark!("c6.agents.snapshot", machine_id);
        let received_at = subscription.received_at;
        let snapshot: AgentsSnapshot = decode_value(std::mem::take(&mut subscription.snapshot))
            .map_err(|error| {
                RequestFailure::Failed(api::project_error(error), Some(received_at))
            })?;
        {
            let mut view = self.remote_agents.lock().unwrap();
            let Some(source) = view
                .0
                .get_mut(machine_id)
                .filter(|source| source.generation == generation)
            else {
                return Ok(());
            };
            source.agents = snapshot
                .agents
                .into_iter()
                .filter(|agent| agent.reference.machine_id == machine_id)
                .map(|mut agent| {
                    let id = agent.reference.agent_id.clone();
                    agent.address = format_agent_address(&id, &source.selector);
                    (id, agent)
                })
                .collect();
            source
                .row
                .observe(MachineResponseState::Responded, Some(received_at));
            let _ = self.remote_changes.send(AgentsChange::SyncUpdated {
                machine: source.view(),
            });
        }
        while let Some(change) = subscription.next_with_receipt().await {
            let change = change?;
            let received_at = change.received_at;
            let mut change: AgentsChange = decode_value(change.value).map_err(|error| {
                RequestFailure::Failed(api::project_error(error), Some(received_at))
            })?;
            let mut view = self.remote_agents.lock().unwrap();
            let Some(source) = view
                .0
                .get_mut(machine_id)
                .filter(|source| source.generation == generation)
            else {
                return Ok(());
            };
            match &mut change {
                AgentsChange::Updated { agent } if agent.reference.machine_id == machine_id => {
                    agent.address =
                        format_agent_address(&agent.reference.agent_id, &source.selector);
                    source
                        .agents
                        .insert(agent.reference.agent_id.clone(), *agent.clone());
                }
                AgentsChange::Removed {
                    machine_id: source_id,
                    agent_id,
                    ..
                } if source_id == machine_id => {
                    source.agents.remove(agent_id);
                }
                _ => continue,
            };
            let _ = self.remote_changes.send(change);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use facade_base::test_support::TestFolder;
    use serde_json::json;

    use super::*;
    use crate::test_support::holder_with_records;

    /// A connected machine's part of the view, with the agents its list named, each with its name
    /// and process state. One that has not sent its list has none.
    fn machine(id: &str, list: Option<&[(&str, &str)]>) -> (String, Source) {
        let agents = list.unwrap_or_default().iter().enumerate();
        let source = Source {
            route: None,
            generation: 1,
            row: MachineStateRow {
                machine_id: id.into(),
                name: id.into(),
                build: None,
                state: match list {
                    Some(_) => MachineResponseState::Responded,
                    None => MachineResponseState::Waiting,
                },
                unreachable: false,
                responded_at: None,
            },
            selector: id.into(),
            agents: agents
                .map(|(number, (name, process))| {
                    let reference = json!({ "machine_id": id, "agent_id": format!("a{number}") });
                    let agent = json!({
                        "reference": reference, "root": reference, "address": format!("a{number}@{id}"),
                        "type": "managed", "name": name, "cli": "claude", "args": [], "cwd": "/",
                        "process": process, "state": "idle", "tools_state": "ready", "yolo": false,
                        "created_at": "2026-12-26T00:00:00.000Z",
                        "started_at": "2026-12-26T00:00:00.000Z",
                    });
                    (format!("a{number}"), serde_json::from_value(agent).unwrap())
                })
                .collect(),
            task: None,
        };
        (id.into(), source)
    }

    #[tokio::test]
    async fn life_9_a_default_name_avoids_those_of_agents_running_on_connected_machines() {
        let folder = TestFolder::new("default-names");
        let daemon = holder_with_records(&folder, 1);
        let names = ["Worker 1", "Ada", "Bo"].map(String::from);
        *daemon.remote_agents.lock().unwrap() = RemoteAgents(BTreeMap::from([
            machine("devbox", Some(&[("ada", "running"), ("Bo", "ended")])),
            machine("just-connected", None),
        ]));
        assert_eq!(
            daemon
                .records
                .reserve_name(daemon.running_names(), Some(&names)),
            "Bo",
            "Worker 1 runs here and Ada on devbox, where Bo has ended"
        );
    }
}
