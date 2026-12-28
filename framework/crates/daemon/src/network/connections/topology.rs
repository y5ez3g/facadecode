//! Live links, full table replacement, and the table advertised to every neighbour.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::SystemTime;

use facade_base::address::{full_machine_id, is_machine_name, short_machine_id};
use facade_base::api_v1::daemon::{
    AdvertiseParams, ConnectedMachine, ConnectionKind, ConnectionState, MachineConnection,
    MachineInfo, MachineState, MachineTransport, SshTransport, methods,
};
use facade_base::api_v1::{ApiVersion, ErrorBody, Notification};
use facade_base::model::machine::MachineIdentity;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use crate::network::connections::routes::{self, Conflict, LiveIdentities, is_uuid_v4};
use crate::network::connections::saved::Waiter;
use crate::network::session::Peer;
use crate::network::ssh::FailedAttempt;
use crate::network::{
    connections::{Event, FrontConnection, MachineGreeting, SessionId, advertise},
    wire,
};
use crate::records::store::{SavedConnection, SavedReader};

pub(in crate::network) struct Topology {
    pub(in crate::network) local: ConnectedMachine,
    pub(in crate::network) links: BTreeMap<SessionId, Link>,
    /// The identities already accepted during a handshake, held until it succeeds or closes.
    pub(in crate::network) pending_links: BTreeMap<SessionId, Link>,
    pub(in crate::network) saved: BTreeMap<String, Saved>,
    pub(in crate::network) remembered_routes: BTreeMap<String, Vec<String>>,
    sleeping: BTreeMap<String, MachineInfo>,
    next: u64,
    selected: BTreeMap<String, Selected>,
}

pub(in crate::network) struct Saved {
    pub(in crate::network) config: SavedConnection,
    pub(in crate::network) argv: Vec<String>,
    pub(in crate::network) reader: Option<SavedReader>,
    pub(in crate::network) generation: u64,
    pub(in crate::network) stop: watch::Sender<bool>,
    pub(in crate::network) passive_waiters: Vec<Waiter>,
    pub(in crate::network) wake_waiters:
        Vec<(crate::network::connections::wake::RouteAttempt, Waiter)>,
    pub(in crate::network) connecting: bool,
    /// The attempt under way can install or upgrade, for a start or resume that needs it.
    pub(in crate::network) installing: bool,
    pub(in crate::network) name: Option<String>,
    pub(in crate::network) last_seen: Option<SystemTime>,
    pub(in crate::network) failure: Option<FailedAttempt>,
    pub(in crate::network) active: Option<SessionId>,
}

pub(in crate::network) struct Link {
    pub(in crate::network) remote: ConnectedMachine,
    pub(in crate::network) api_version: ApiVersion,
    pub(in crate::network) origin: Origin,
    pub(in crate::network) peer: Arc<Peer>,
    pub(in crate::network) table: BTreeMap<String, MachineInfo>,
    pub(in crate::network) recheck: Option<LinkRecheck>,
}

pub(in crate::network) struct LinkRecheck {
    pub(in crate::network) replacement: SessionId,
    pub(in crate::network) task: JoinHandle<()>,
}

impl Drop for LinkRecheck {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Link {
    fn foreground_ssh(&self) -> Option<&SshTransport> {
        match &self.origin {
            Origin::Front(FrontConnection {
                kind: ConnectionKind::Temporary,
                transport: MachineTransport::Ssh(transport),
                ..
            }) => Some(transport),
            _ => None,
        }
    }
}

pub(in crate::network) enum Origin {
    Incoming,
    Front(FrontConnection),
    Saved {
        machine_id: String,
        generation: u64,
        source: String,
        reader: Option<SavedReader>,
    },
}

impl Origin {
    fn describe(&self, remote: &ConnectedMachine) -> String {
        match self {
            Self::Incoming => format!(
                "Incoming session from {} ({})",
                remote.name, remote.machine_id
            ),
            Self::Front(front) => match &front.transport {
                MachineTransport::Bridge => {
                    format!("Bridge to {} ({})", remote.name, remote.machine_id)
                }
                MachineTransport::Ssh(ssh) => {
                    ssh_source(&ssh.ssh_destination, ssh.remote_home.as_deref())
                }
            },
            Self::Saved { source, .. } => source.clone(),
        }
    }
}

pub(in crate::network) fn ssh_source(destination: &str, home: Option<&str>) -> String {
    match home {
        Some(home) => format!("SSH {destination} --home {home:?}"),
        None => format!("SSH {destination}"),
    }
}

struct Selected {
    row: MachineInfo,
    via: Option<SessionId>,
}

impl Topology {
    pub(in crate::network) fn new(local: ConnectedMachine) -> Self {
        let mut state = Self {
            local,
            links: BTreeMap::new(),
            pending_links: BTreeMap::new(),
            saved: BTreeMap::new(),
            remembered_routes: BTreeMap::new(),
            sleeping: BTreeMap::new(),
            next: 1,
            selected: BTreeMap::new(),
        };
        state.selected = state.select();
        state
    }

    pub(in crate::network) fn number(&mut self) -> u64 {
        let next = self.next;
        self.next += 1;
        next
    }

    pub(in crate::network) fn machines(&self) -> Vec<MachineInfo> {
        self.selected.values().map(|row| row.row.clone()).collect()
    }

    /// A reconnect can finish while an earlier SSH process still holds its local pipe open.
    /// The machine table can merge multiple links, so each earlier copy has to answer on its
    /// own stream before it can supply a route again. A foreground SSH link copies the earlier
    /// links over its transport. An incoming session copies the earlier incoming sessions from
    /// the same boot of that machine, whose streams can die without closing on this side.
    pub(in crate::network) fn equivalent_earlier_links(&self, link: &Link) -> Vec<SessionId> {
        if let Some(transport) = link.foreground_ssh() {
            return self.earlier_links(link, |old| old.foreground_ssh() == Some(transport));
        }
        if matches!(link.origin, Origin::Incoming) {
            return self.earlier_links(link, |old| matches!(old.origin, Origin::Incoming));
        }
        Vec::new()
    }

    fn earlier_links(&self, link: &Link, equivalent: impl Fn(&Link) -> bool) -> Vec<SessionId> {
        self.links
            .iter()
            .filter(|(_, old)| {
                old.remote.machine_id == link.remote.machine_id
                    && old.remote.boot_id == link.remote.boot_id
                    && equivalent(old)
            })
            .map(|(&id, _)| id)
            .collect()
    }

    pub(in crate::network) fn route(&self, machine: &str) -> Option<(&Arc<Peer>, &MachineInfo)> {
        let selected = self.selected.get(machine)?;
        let link = self.links.get(&selected.via?)?;
        Some((&link.peer, &selected.row))
    }

    pub(in crate::network) fn direct(&self, machine: &str) -> Option<&Arc<Peer>> {
        self.direct_link(machine).map(|link| &link.peer)
    }

    /// Whether `machine` is connected directly over its saved connection and runs a build that
    /// ranks lower than this one's: a start or a resume onto it upgrades it.
    pub(in crate::network) fn runs_older(&self, machine: &str) -> bool {
        self.saved.contains_key(machine)
            && self.direct_link(machine).is_some_and(|link| {
                facade_base::build::compare(&link.remote.build, &self.local.build)
                    == Some(std::cmp::Ordering::Less)
            })
    }

    pub(in crate::network) fn direct_link(&self, machine: &str) -> Option<&Link> {
        let selected = self.selected.get(machine)?;
        if selected.row.route.as_ref()?.len() != 1 {
            return None;
        }
        self.links.get(&selected.via?)
    }

    pub(in crate::network) fn query_machines(
        &self,
    ) -> BTreeMap<String, crate::network::connections::QueryRoute> {
        use crate::network::connections::QueryRoute;

        let mut ids: BTreeMap<_, _> = self
            .selected
            .values()
            .filter(|entry| {
                entry.row.route.is_some()
                    || self.advertised_wake_path(&entry.row.machine_id).is_some()
            })
            .map(|entry| (entry.row.machine_id.clone(), QueryRoute::Current))
            .collect();
        for (id, route) in &self.remembered_routes {
            if self.can_open_first_hop(route) {
                ids.entry(id.clone()).or_insert(QueryRoute::Remembered);
            }
        }
        ids
    }

    pub(in crate::network) fn observe_sleeping(&mut self, session: SessionId) {
        let Some(link) = self.links.get(&session) else {
            return;
        };
        let id = &link.remote.machine_id;
        if let Some(saved) = self.saved.get_mut(id) {
            saved.failure = Some(FailedAttempt::sleeping());
        } else {
            let mut row = link.table[id].clone();
            row.state = MachineState::Sleeping;
            row.last_seen = Some(facade_base::time::iso_time(SystemTime::now()));
            row.boot_id = None;
            row.build = None;
            row.route = None;
            row.connections.clear();
            self.sleeping.insert(id.clone(), row);
        }
    }

    pub(in crate::network) fn clear_sleeping(&mut self, machine_id: &str) {
        self.sleeping.remove(machine_id);
    }

    /// A local saved connection or a saved destination announced by an online machine.
    pub(in crate::network) fn advertised_wake_path(&self, machine: &str) -> Option<Vec<String>> {
        if self.saved.contains_key(machine) {
            return Some(vec![machine.to_owned()]);
        }
        self.selected
            .values()
            .filter(|entry| entry.via.is_some())
            .filter_map(|entry| {
                let row = &entry.row;
                row_has_saved(row, machine).then(|| {
                    let mut path = row.route.clone().expect("selected route");
                    path.push(machine.to_owned());
                    path
                })
            })
            .min_by(|a, b| (a.len(), a).cmp(&(b.len(), b)))
    }

    pub(in crate::network) fn wake_path(&self, machine: &str) -> Option<Vec<String>> {
        self.advertised_wake_path(machine).or_else(|| {
            self.remembered_routes
                .get(machine)
                .filter(|route| self.can_open_first_hop(route))
                .cloned()
        })
    }

    fn can_open_first_hop(&self, route: &[String]) -> bool {
        route
            .first()
            .is_some_and(|first| self.saved.contains_key(first) || self.direct(first).is_some())
    }

    /// NET-4. Only an authenticated direct hop's complete table can disprove its own edge.
    fn has_broken_hop(&self, route: &[String]) -> bool {
        route.windows(2).any(|edge| {
            let (owner, next) = (&edge[0], &edge[1]);
            let Some(direct) = self.direct_link(owner) else {
                return false;
            };
            let lacks_hop = |link: &Link| {
                let Some(row) = link.table.get(owner) else {
                    return false;
                };
                let has_connection = row.connections.iter().any(|edge| edge.machine_id == *next);
                let has_live_hop = link
                    .table
                    .get(next)
                    .and_then(|row| row.route.as_deref())
                    .is_some_and(|path| path.len() == 2 && path[0] == *owner);
                !has_connection && !has_live_hop
            };
            // A second live session to the same peer can still carry evidence for the edge.
            lacks_hop(direct)
                && self
                    .routable_links()
                    .filter(|(_, link)| link.remote.machine_id == *owner)
                    .all(|(_, link)| lacks_hop(link))
        })
    }

    pub(in crate::network) fn identity(&self, machine_id: &str) -> MachineIdentity {
        let name = self
            .selected
            .get(machine_id)
            .map_or(machine_id, |selected| selected.row.name.as_str());
        MachineIdentity {
            machine_id: machine_id.to_owned(),
            name: name.to_owned(),
        }
    }

    pub(in crate::network) fn check_peer(
        &self,
        greeting: &MachineGreeting,
        origin: &Origin,
    ) -> Result<(), ErrorBody> {
        if greeting.api_version != ApiVersion::MIN {
            return Err(ErrorBody::invalid_argument(
                "Unexpected machine API version.",
            ));
        }
        let remote = &greeting.machine;
        if !is_uuid_v4(&remote.machine_id)
            || !is_uuid_v4(&remote.boot_id)
            || !is_machine_name(&remote.name)
        {
            return Err(ErrorBody::invalid_argument(
                "A machine introduction requires a valid name and lowercase UUID v4 machine and boot IDs.",
            ));
        }
        self.identities(None)?
            .observe(&remote.machine_id, &remote.boot_id, || {
                format!("{} (boot {})", origin.describe(remote), remote.boot_id)
            })
            .map_err(conflicted)?;
        if remote.machine_id == self.local.machine_id {
            return Err(wire::error(
                "refused",
                "This connection leads back to the same Facade Framework data folder.",
            ));
        }
        Ok(())
    }

    /// The previous table of this same link is replaced, so it cannot conflict with the new one.
    pub(in crate::network) fn validate_table(
        &self,
        session: Option<SessionId>,
        remote: &ConnectedMachine,
        origin: &Origin,
        table: AdvertiseParams,
    ) -> Result<BTreeMap<String, MachineInfo>, ErrorBody> {
        let source = origin.describe(remote);
        let mut identities = self.identities(session)?;
        identities
            .observe(&remote.machine_id, &remote.boot_id, || {
                format!("{source} (boot {})", remote.boot_id)
            })
            .map_err(conflicted)?;
        let mut rows = BTreeMap::new();
        let mut offline = Vec::new();
        let mut seen = BTreeSet::new();
        for mut row in table.machines {
            advertise::normalize_incoming(&mut row);
            if !is_uuid_v4(&row.machine_id)
                || !is_machine_name(&row.name)
                || row.connections.iter().any(|connection| {
                    !is_uuid_v4(&connection.machine_id)
                        || !is_uuid_v4(&connection.initiator_machine_id)
                })
            {
                return Err(ErrorBody::invalid_argument(
                    "The machine table has an invalid identity.",
                ));
            }
            if !seen.insert(row.machine_id.clone()) {
                return Err(ErrorBody::invalid_argument(
                    "The machine table repeats a machine.",
                ));
            }
            if row.route.is_none() && row.boot_id.is_none() && row.state != MachineState::Online {
                offline.push(row);
                continue;
            }
            let (Some(boot), Some(path), Some(_)) = (&row.boot_id, row.route.take(), &row.build)
            else {
                return Err(ErrorBody::invalid_argument(
                    "The machine table has an incomplete row.",
                ));
            };
            if !is_uuid_v4(boot) || path.iter().any(|hop| !is_uuid_v4(hop)) {
                return Err(ErrorBody::invalid_argument(
                    "The machine table has an invalid live route.",
                ));
            }
            if row.machine_id == self.local.machine_id {
                identities
                    .observe(&row.machine_id, boot, || {
                        describe_path(&source, &path, boot)
                    })
                    .map_err(conflicted)?;
                continue;
            }
            let Some(path) = routes::through(
                &self.local.machine_id,
                &remote.machine_id,
                &row.machine_id,
                path,
            )
            .map_err(ErrorBody::invalid_argument)?
            else {
                continue;
            };
            identities
                .observe(&row.machine_id, boot, || {
                    describe_path(&source, &path, boot)
                })
                .map_err(conflicted)?;
            row.route = Some(path);
            row.state = MachineState::Online;
            rows.insert(row.machine_id.clone(), row);
        }
        if !rows.contains_key(&remote.machine_id) {
            return Err(ErrorBody::invalid_argument(
                "The peer is missing from its machine table.",
            ));
        }
        // An offline row has an owner with a live route and a saved connection to it.
        // Discard a row when its owner was filtered because the route leads back to us.
        for row in offline {
            if row.machine_id != self.local.machine_id
                && rows
                    .values()
                    .any(|owner| owner.route.is_some() && row_has_saved(owner, &row.machine_id))
            {
                rows.insert(row.machine_id.clone(), row);
            }
        }
        Ok(rows)
    }

    fn identities(&self, except: Option<SessionId>) -> Result<LiveIdentities, ErrorBody> {
        let mut identities = LiveIdentities::default();
        identities
            .observe(&self.local.machine_id, &self.local.boot_id, || {
                format!(
                    "This Facade Framework data folder ({}, boot {})",
                    self.local.machine_id, self.local.boot_id
                )
            })
            .map_err(conflicted)?;
        for (&id, link) in self.links.iter().chain(&self.pending_links) {
            if Some(id) == except {
                continue;
            }
            let source = link.origin.describe(&link.remote);
            for row in link.table.values() {
                let (Some(boot), Some(path)) = (row.boot_id.as_deref(), row.route.as_deref())
                else {
                    continue;
                };
                identities
                    .observe(&row.machine_id, boot, || describe_path(&source, path, boot))
                    .map_err(conflicted)?;
            }
        }
        Ok(identities)
    }

    pub(in crate::network) fn publish(
        &mut self,
        events: &mpsc::UnboundedSender<Event>,
        joined: Option<SessionId>,
    ) {
        let selected = self.select();
        let changed = selected
            .values()
            .map(|entry| &entry.row)
            .ne(self.selected.values().map(|entry| &entry.row));
        let switched = selected.iter().any(|(key, current)| {
            self.selected
                .get(key)
                .is_some_and(|old| old.via != current.via)
        });
        self.remembered_routes
            .extend(selected.values().filter_map(|entry| {
                let route = entry.row.route.as_ref()?;
                let (first, rest) = route.split_first()?;
                if rest.is_empty() || !self.saved.contains_key(first) {
                    return None;
                }
                let saved = route.windows(2).all(|edge| {
                    selected
                        .get(&edge[0])
                        .is_some_and(|owner| row_has_saved(&owner.row, &edge[1]))
                });
                saved.then(|| (entry.row.machine_id.clone(), route.clone()))
            }));
        self.selected = selected;
        let retired_routes: Vec<_> = self
            .remembered_routes
            .iter()
            .filter(|(_, route)| self.has_broken_hop(route))
            .map(|(id, _)| id.clone())
            .collect();
        for id in &retired_routes {
            self.remembered_routes.remove(id);
        }
        if !changed && !switched && joined.is_none() && retired_routes.is_empty() {
            return;
        }
        if changed || joined.is_some() {
            let table = advertise::encode(self.machines());
            for (&id, link) in &self.links {
                if changed || Some(id) == joined {
                    let _activity = link.peer.hold_table_sync();
                    link.peer
                        .notify(Notification::new(methods::ADVERTISE, &table));
                }
            }
        }
        if changed || switched || !retired_routes.is_empty() {
            let machines = self.machines();
            // NET-4. Capture these paths with the machine rows that produced them.
            let remembered_routes = machines
                .iter()
                .filter(|row| row.route.is_some())
                .filter_map(|row| {
                    let route = self.remembered_routes.get(&row.machine_id)?;
                    Some((row.machine_id.clone(), route.clone()))
                })
                .collect();
            let _ = events.send(Event::RoutesChanged {
                machines,
                remembered_routes,
                retired_routes,
            });
        }
    }

    fn routable_links(&self) -> impl Iterator<Item = (SessionId, &Link)> {
        self.links
            .iter()
            .filter_map(|(&id, link)| link.recheck.is_none().then_some((id, link)))
    }

    fn select(&self) -> BTreeMap<String, Selected> {
        let own = MachineInfo {
            machine_id: self.local.machine_id.clone(),
            short_id: short_machine_id(&self.local.machine_id),
            boot_id: Some(self.local.boot_id.clone()),
            name: self.local.name.clone(),
            selector: full_machine_id(&self.local.machine_id),
            state: MachineState::Online,
            last_seen: None,
            ssh_error: None,
            build: Some(self.local.build.clone()),
            route: Some(Vec::new()),
            connections: self.connections(),
        };
        let mut selected = BTreeMap::from([(
            own.machine_id.clone(),
            Selected {
                row: own,
                via: None,
            },
        )]);
        for (via, link) in self.routable_links() {
            for row in link.table.values() {
                let Some(route) = row.route.as_deref() else {
                    continue;
                };
                let better = selected.get(&row.machine_id).is_none_or(|current| {
                    routes::preferred(route, current.row.route.as_deref().expect("selected route"))
                });
                if better {
                    selected.insert(
                        row.machine_id.clone(),
                        Selected {
                            row: row.clone(),
                            via: Some(via),
                        },
                    );
                }
            }
        }
        let own = &selected[&self.local.machine_id].row;
        let offline: Vec<_> = own
            .connections
            .iter()
            .filter_map(|connection| {
                let saved = self.saved.get(&connection.machine_id)?;
                (connection.initiator_machine_id == self.local.machine_id
                    && connection.kind == ConnectionKind::Saved)
                    .then(|| {
                        (
                            connection.machine_id.clone(),
                            saved.offline(connection.clone()),
                        )
                    })
            })
            .collect();
        for (machine_id, row) in offline {
            selected
                .entry(machine_id)
                .or_insert(Selected { row, via: None });
        }
        for (_, link) in self.routable_links() {
            for row in link.table.values().filter(|row| row.route.is_none()) {
                selected
                    .entry(row.machine_id.clone())
                    .or_insert_with(|| Selected {
                        row: row.clone(),
                        via: None,
                    });
            }
        }
        for (id, row) in &self.sleeping {
            selected.entry(id.clone()).or_insert_with(|| Selected {
                row: row.clone(),
                via: None,
            });
        }
        selected
    }

    fn connections(&self) -> Vec<MachineConnection> {
        let local = &self.local.machine_id;
        let mut connections: Vec<_> = self
            .saved
            .values()
            .map(|saved| MachineConnection {
                machine_id: saved.config.machine_id.clone(),
                initiator_machine_id: local.clone(),
                kind: ConnectionKind::Saved,
                transport: Some(SshTransport {
                    ssh_destination: saved.config.ssh_destination.clone(),
                    ssh_args: if saved.argv.is_empty() {
                        vec![saved.config.ssh_destination.clone()]
                    } else {
                        saved.argv.clone()
                    },
                    remote_home: saved.config.remote_home.clone(),
                }),
                state: match (saved.interaction(), saved.active) {
                    (_, Some(_)) => ConnectionState::Connected,
                    (Some(_), None) => ConnectionState::SshInteractionRequired,
                    (None, None) => ConnectionState::Disconnected,
                },
                ssh_interaction: saved.interaction().cloned(),
            })
            .collect();
        for (_, link) in self.routable_links() {
            match &link.origin {
                Origin::Front(front) => {
                    let transport = match &front.transport {
                        MachineTransport::Ssh(ssh) => Some(ssh.clone()),
                        MachineTransport::Bridge => None,
                    };
                    merge_connection(
                        &mut connections,
                        MachineConnection {
                            machine_id: link.remote.machine_id.clone(),
                            initiator_machine_id: local.clone(),
                            kind: front.kind,
                            transport,
                            state: ConnectionState::Connected,
                            ssh_interaction: None,
                        },
                    );
                }
                Origin::Incoming => {
                    let remote = &link.remote.machine_id;
                    for connection in &link.table[remote].connections {
                        if connection.machine_id != *local
                            || connection.initiator_machine_id != *remote
                            || connection.state != ConnectionState::Connected
                        {
                            continue;
                        }
                        let mut connection = connection.clone();
                        connection.machine_id = remote.clone();
                        merge_connection(&mut connections, connection);
                    }
                }
                Origin::Saved { .. } => {}
            }
        }
        connections.sort_by(|a, b| connection_key(a).cmp(&connection_key(b)));
        connections
    }
}

fn row_has_saved(row: &MachineInfo, machine: &str) -> bool {
    row.connections.iter().any(|connection| {
        connection.kind == ConnectionKind::Saved
            && connection.machine_id == machine
            && connection.initiator_machine_id == row.machine_id
    })
}

fn connection_key(connection: &MachineConnection) -> (&str, &str, u8, Option<&str>, Option<&str>) {
    let transport = connection.transport.as_ref();
    (
        &connection.machine_id,
        &connection.initiator_machine_id,
        connection.kind as u8,
        transport.map(|ssh| ssh.ssh_destination.as_str()),
        transport.and_then(|ssh| ssh.remote_home.as_deref()),
    )
}

fn merge_connection(connections: &mut Vec<MachineConnection>, connected: MachineConnection) {
    if let Some(previous) = connections
        .iter_mut()
        .find(|row| connection_key(row) == connection_key(&connected))
    {
        *previous = connected;
    } else {
        connections.push(connected);
    }
}

fn describe_path(source: &str, route: &[String], boot: &str) -> String {
    format!("{source} via {} (boot {boot})", route.join(" -> "))
}

fn conflicted(Conflict { machine_id, paths }: Conflict) -> ErrorBody {
    let mut error = wire::error(
        "machine_id_conflict",
        format!(
            "Machine ID {machine_id} is used by two running daemons. Data folders: {} and {}. Use a new, empty Facade Framework data folder on the copied machine.",
            paths[0], paths[1],
        ),
    );
    wire::detail(&mut error, "machine_id", serde_json::json!(machine_id));
    wire::detail(&mut error, "paths", serde_json::json!(paths));
    error
}
