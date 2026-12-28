//! Manages connections to other machines and looks up local and remote agents.

// Machines and their agents.
mod directory;
mod lookup;
mod machines;
mod remote_agents;

// Live connections and routes to other machines.
mod connections;

// Machine sessions and SSH connection setup.
mod activity;
mod session;
mod ssh;
mod wire;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use facade_base::api_v1::daemon::{AgentsChange, ConnectedMachine, MachineInfo};
use facade_base::task::blocking_in_place;
use tokio::sync::{broadcast, mpsc};

use self::activity::SessionHold;
use self::connections::{Connections, Event};
use self::remote_agents::RemoteAgents;
use self::wire::SessionWork;
use crate::records::{MAX_QUEUED_AGENT_CHANGES, MachineObservation, Records, Work, log};

pub(crate) use connections::RouteHold;
pub(crate) use directory::{
    LIST_DEADLINE, QueriedAgents, Query, agent_label_of, require_person, sender_from,
};
pub(crate) use lookup::{OperationTarget, Reach, lookup, lookup_matches};
pub(crate) use machines::{
    AgentAddresses, MachineStream, RemoveOverSsh, agent_caller, machine_address_part,
    machine_query_failure, machine_query_result, machine_selector, project_machine_query,
};
pub(crate) use session::{
    CallContext, CallProgress, Forwarded, StartupNotice, StopNotice, TargetReply, TargetRequest,
    WatchRoute,
};
pub(crate) use wire::is_uuid_v4;

/// Connections to other machines and the information they report about themselves and their agents.
pub(crate) struct Network {
    records: Arc<Records>,
    connections: Connections,
    /// The lock held while updating saved machine records or changing the local machine's name.
    machine_changes: tokio::sync::Mutex<()>,
    /// Notifications that prompt subscribers to refresh the machine table.
    machine_views: broadcast::Sender<()>,
    /// The agent lists reported by connected machines.
    remote_agents: Mutex<RemoteAgents>,
    /// Changes to `remote_agents` for clients watching the `agents` topic.
    remote_changes: broadcast::Sender<AgentsChange>,
    remove_over_ssh: RemoveOverSsh,
}

impl Network {
    /// Creates a network for `local` with no connections. `home` is the machine's Facade home and
    /// can be `None` in tests. Pass the receiver for `events` to [`Network::start`].
    pub(crate) fn new(
        records: Arc<Records>,
        local: ConnectedMachine,
        home: Option<PathBuf>,
        events: mpsc::UnboundedSender<Event>,
        remove_over_ssh: RemoveOverSsh,
    ) -> Network {
        Network {
            records,
            connections: Connections::new(local, home, events),
            machine_changes: tokio::sync::Mutex::new(()),
            machine_views: broadcast::channel(MAX_QUEUED_AGENT_CHANGES).0,
            remote_agents: Mutex::default(),
            remote_changes: broadcast::channel(MAX_QUEUED_AGENT_CHANGES).0,
            remove_over_ssh,
        }
    }

    /// Restores saved connections and starts processing `events`. Passes incoming requests from
    /// other machines to `on_request`, which returns `false` if the request handler is no longer
    /// available.
    pub(crate) fn start(
        self: &Arc<Self>,
        events: mpsc::UnboundedReceiver<Event>,
        on_request: impl Fn(TargetRequest) -> bool + Send + Sync + 'static,
    ) -> anyhow::Result<()> {
        let lifecycle = self.records.lifecycle().clone();
        self.connections.set_session_work(move |work| {
            let work = match work {
                SessionWork::Call => Work::Call,
                SessionWork::Open | SessionWork::Viewer | SessionWork::Foreground => {
                    Work::MachineSession
                }
            };
            lifecycle
                .begin(work)
                .map(|guard| Box::new(guard) as SessionHold)
        });
        self.connections.set_target(on_request);
        // The names machines were last seen with, for errors about one that is not in the live
        // table.
        let store = self.records.store().clone();
        self.connections.set_machine_names(move |machine_id| {
            blocking_in_place(|| store.known_machine_names())
                .ok()?
                .remove(machine_id)
        });
        self.restore_machine_connections()?;
        tokio::spawn(follow_network(self.clone(), events));
        Ok(())
    }

    /// Returns a hold on the route to `machine_id`, if available. The hold prevents this daemon
    /// from closing the connection for inactivity.
    pub(crate) fn hold_route(&self, machine_id: &str) -> Option<RouteHold> {
        self.connections.hold_route(machine_id)
    }

    /// Returns the information this machine sends when introducing itself to another machine.
    pub(crate) fn local_hello(&self) -> ConnectedMachine {
        self.connections.local_hello()
    }

    /// Lists this machine and the machines for which it has a route or a saved connection.
    pub(crate) fn machines(&self) -> Vec<MachineInfo> {
        self.connections.machines()
    }

    /// Subscribes to updates to the machine table.
    pub(crate) fn subscribe_machines(&self) -> broadcast::Receiver<()> {
        self.machine_views.subscribe()
    }

    /// Subscribes to agent updates from connected machines.
    pub(crate) fn subscribe_agents(&self) -> broadcast::Receiver<AgentsChange> {
        self.remote_changes.subscribe()
    }

    /// Notifies directly connected machines that this daemon is shutting down after a period of
    /// inactivity.
    pub(crate) async fn announce_sleeping(&self) {
        self.connections.announce_sleeping().await;
    }
}

async fn follow_network(network: Arc<Network>, mut events: mpsc::UnboundedReceiver<Event>) {
    while let Some(event) = events.recv().await {
        match event {
            Event::RoutesChanged {
                machines,
                remembered_routes,
                retired_routes,
            } => {
                let observations = machines
                    .iter()
                    .filter(|row| {
                        row.machine_id != network.records.machine_id() && row.route.is_some()
                    })
                    .map(|row| MachineObservation {
                        machine_id: &row.machine_id,
                        name: &row.name,
                        remembered_route: remembered_routes.get(&row.machine_id).map(Vec::as_slice),
                    });
                if let Err(error) = blocking_in_place(|| {
                    network
                        .records
                        .store()
                        .remember_topology(observations, &retired_routes)
                }) {
                    log(
                        "warn",
                        &format!("could not save the machine topology: {error:#}"),
                    );
                }
                network.follow_remote_agents(&machines);
                network.publish_machine_table();
            }
            Event::ConnectionFailed { config, error } => {
                log(
                    "warn",
                    &format!("saved machine {}: {}", config.machine_id, error.message),
                );
                network.publish_machine_table();
            }
            Event::SavedSshReader {
                machine_id,
                generation,
            } => {
                let _changing = network.machine_changes.lock().await;
                if let Some(reader) = network
                    .connections
                    .saved_ssh_reader(&machine_id, generation)
                    && let Err(error) = blocking_in_place(|| {
                        network
                            .records
                            .store()
                            .remember_ssh_reader(&machine_id, reader)
                    })
                {
                    log("warn", &format!("could not save an SSH reader: {error:#}"));
                }
            }
            Event::SessionOpened { session, machine } => log(
                "info",
                &format!("machine {} opened session {session:?}", machine.machine_id),
            ),
            Event::SessionClosed {
                session,
                machine_id,
            } => log(
                "info",
                &format!("machine {machine_id} closed session {session:?}"),
            ),
        }
    }
}
