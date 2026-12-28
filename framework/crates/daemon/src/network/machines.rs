//! Authorizes machine streams and applies local machine operations.

use std::collections::HashMap;
use std::sync::Arc;

use facade_base::address::{self as addresses, MachineSelector, is_machine_name};
use facade_base::api_v1::{self, ApiVersion, daemon as wire};
use facade_base::model::agent::ManagedAgent;
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::machine::MachineQueryResult;
use facade_base::sockets::{ServerReader, ServerWriter};
use facade_base::ssh::{AuthorizationRequiresAdministrator, parse_ssh_destination};
use facade_base::task::blocking_in_place;
use facade_base::{
    model::agent::AgentRef,
    model::machine::{MachineIdentity, MachineQueryStatus},
};
use tokio::io::BufReader;
use tokio::sync::mpsc;

use crate::Daemon;
use crate::access::server::Client;
use crate::network::connections::{Event, FrontConnection, MachineGreeting, is_uuid_v4};
use crate::network::directory::{machine_query_failure, machine_query_result, machine_selector};
use crate::network::lookup::root_of;
use crate::records::{MachineObservation, SavedConnection, SavedSsh, Work, WorkGuard, api};

/// The agent addresses in one machine view, with a selector shared by all rows of a holder.
pub(crate) struct AgentAddresses {
    visible: Vec<MachineIdentity>,
    selectors: HashMap<String, String>,
}

impl AgentAddresses {
    pub(crate) fn address(
        &mut self,
        machine_id: &str,
        agent_id: &str,
    ) -> Result<String, ErrorBody> {
        if let Some(selector) = self.selectors.get(machine_id) {
            return Ok(addresses::format_agent_address(agent_id, selector));
        }
        Ok(addresses::format_agent_address(
            agent_id,
            &self.selector(machine_id)?,
        ))
    }

    pub(crate) fn selector(&mut self, machine_id: &str) -> Result<String, ErrorBody> {
        let selector = machine_address_part(machine_id, &self.visible)?;
        self.selectors
            .insert(machine_id.to_owned(), selector.clone());
        Ok(selector)
    }
}

pub(crate) enum MachineStream {
    Incoming(MachineGreeting, WorkGuard),
    Foreground(FrontConnection, WorkGuard),
}

pub(crate) fn agent_caller(info: &ManagedAgent) -> wire::Caller {
    wire::Caller::Agent {
        agent: api::wire_ref(&info.reference()),
        root: api::wire_ref(&root_of(info)),
        yolo: info.yolo,
    }
}

pub(crate) async fn follow_network(
    daemon: Arc<Daemon>,
    mut events: mpsc::UnboundedReceiver<Event>,
) {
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
                        row.machine_id != daemon.records.machine_id() && row.route.is_some()
                    })
                    .map(|row| MachineObservation {
                        machine_id: &row.machine_id,
                        name: &row.name,
                        remembered_route: remembered_routes.get(&row.machine_id).map(Vec::as_slice),
                    });
                if let Err(error) = blocking_in_place(|| {
                    daemon
                        .records
                        .store()
                        .remember_topology(observations, &retired_routes)
                }) {
                    crate::records::log(
                        "warn",
                        &format!("could not save the machine topology: {error:#}"),
                    );
                }
                daemon.follow_remote_agents(&machines);
                daemon.publish_machine_table();
            }
            Event::ConnectionFailed { config, error } => {
                crate::records::log(
                    "warn",
                    &format!("saved machine {}: {}", config.machine_id, error.message),
                );
                daemon.publish_machine_table();
            }
            Event::SavedSshReader {
                machine_id,
                generation,
            } => {
                let _changing = daemon.machine_changes.lock().await;
                if let Some(reader) = daemon.network.saved_ssh_reader(&machine_id, generation)
                    && let Err(error) = blocking_in_place(|| {
                        daemon
                            .records
                            .store()
                            .remember_ssh_reader(&machine_id, reader)
                    })
                {
                    crate::records::log(
                        "warn",
                        &format!("could not save an SSH reader: {error:#}"),
                    );
                }
            }
            Event::SessionOpened { session, machine } => crate::records::log(
                "info",
                &format!("machine {} opened session {session:?}", machine.machine_id),
            ),
            Event::SessionClosed {
                session,
                machine_id,
            } => crate::records::log(
                "info",
                &format!("machine {machine_id} closed session {session:?}"),
            ),
        }
    }
}

impl Daemon {
    pub(crate) fn machine_hello_plan(
        &self,
        hello: wire::HelloParams,
        api_version: ApiVersion,
    ) -> Result<(wire::HelloResult, MachineStream), api_v1::ErrorBody> {
        let remote = hello.machine.ok_or_else(|| {
            api_v1::ErrorBody::invalid_argument("A machine hello requires an introduction")
        })?;
        let greeting = MachineGreeting {
            machine: wire::ConnectedMachine {
                machine_id: remote.machine_id,
                boot_id: remote.boot_id,
                name: remote.name,
                build: hello.build,
                ssh_cleans_processes: remote.ssh_cleans_processes,
            },
            api_version,
            foreground: hello.foreground,
        };
        self.network.check_peer(&greeting)?;
        let local = self.network.local_hello();
        Ok((
            wire::HelloResult {
                api_version,
                build: local.build,
                machine_id: local.machine_id,
                machine: Some(wire::MachineHelloResult {
                    boot_id: local.boot_id,
                    name: local.name,
                    ssh_cleans_processes: local.ssh_cleans_processes,
                }),
                pid: std::process::id(),
                agent_count: self.records.active_count() as u64,
                keeper: None,
                topics: wire::topic_names(wire::ClientKind::Machine),
                ops: wire::operation_names(wire::ClientKind::Machine),
                project_restore_warnings: Vec::new(),
            },
            MachineStream::Incoming(greeting, self.hold_machine_handoff()?),
        ))
    }

    pub(crate) fn machine_connect_plan(
        &self,
        client: &Client,
        args: wire::MachineConnectArgs,
    ) -> Result<(wire::MachineConnectResult, MachineStream), api_v1::ErrorBody> {
        if client.kind != wire::ClientKind::Terminal {
            return Err(api::error(
                "refused",
                "Only a terminal client can open an SSH connection",
            ));
        }
        let wire::MachineConnectArgs {
            transport,
            kind,
            expected_machine_id,
        } = args;
        let saved = kind == wire::ConnectionKind::Saved;
        if expected_machine_id
            .as_ref()
            .is_some_and(|id| !saved || !is_uuid_v4(id))
        {
            return Err(api_v1::ErrorBody::invalid_argument(
                "Expected_machine_id must be a full machine ID for a saved connection",
            ));
        }
        let (transport, expected_machine_id) = match transport {
            wire::MachineTransportInput::Ssh {
                ssh_destination,
                ssh_args,
                remote_home,
            } => {
                let argv = checked_ssh_args(&ssh_destination, ssh_args.unwrap_or_default())
                    .map_err(api::project_error)?;
                let expected = if saved {
                    let known = self
                        .saved_ssh()
                        .map_err(api::project_error)?
                        .into_iter()
                        .find(|saved| saved.argv == argv && saved.config.remote_home == remote_home)
                        .map(|saved| saved.config.machine_id);
                    if let (Some(known), Some(given)) = (&known, &expected_machine_id)
                        && known != given
                    {
                        let mut error = api::error(
                            "machine_id_mismatch",
                            format!(
                                "The saved SSH destination expects machine ID {known}; received {given}"
                            ),
                        );
                        error.data.details = Some(serde_json::Map::from_iter([
                            (
                                "expected_machine_id".into(),
                                serde_json::Value::String(known.clone()),
                            ),
                            (
                                "machine_id".into(),
                                serde_json::Value::String(given.clone()),
                            ),
                        ]));
                        return Err(error);
                    }
                    expected_machine_id.or(known)
                } else {
                    None
                };
                (
                    wire::MachineTransport::Ssh(wire::SshTransport {
                        ssh_destination,
                        ssh_args: argv,
                        remote_home,
                    }),
                    expected,
                )
            }
            wire::MachineTransportInput::Bridge if !saved => (wire::MachineTransport::Bridge, None),
            _ => {
                return Err(api_v1::ErrorBody::invalid_argument(
                    "A bridged machine session is temporary",
                ));
            }
        };
        let result = wire::MachineConnectResult {
            transport: transport.clone(),
            expected_machine_id: expected_machine_id.clone(),
        };
        let session = FrontConnection {
            transport,
            kind,
            expected_machine_id,
        };
        Ok((
            result,
            MachineStream::Foreground(session, self.hold_machine_handoff()?),
        ))
    }

    fn hold_machine_handoff(&self) -> Result<WorkGuard, api_v1::ErrorBody> {
        self.records
            .lifecycle()
            .begin(Work::Call)
            .ok_or_else(|| api::error("unavailable", "Facade Framework is shutting down"))
    }

    pub(crate) async fn serve_machine_stream(
        &self,
        stream: MachineStream,
        read: BufReader<ServerReader>,
        write: ServerWriter,
    ) -> anyhow::Result<()> {
        match stream {
            MachineStream::Incoming(remote, initial_work) => {
                self.network
                    .accept_with_work(remote, read, write, Some(Box::new(initial_work)))
                    .await
            }
            MachineStream::Foreground(session, initial_work) => {
                let transport = session.transport.clone();
                let save = session.kind == wire::ConnectionKind::Saved;
                self.network
                    .connect_with_saved(
                        session,
                        read,
                        write,
                        Some(Box::new(initial_work)),
                        |remote: wire::ConnectedMachine| async move {
                            let changing = self.machine_changes.lock().await;
                            let (first, saved) = match &transport {
                                wire::MachineTransport::Ssh(ssh) if save => {
                                    let saved = SavedSsh {
                                        config: SavedConnection {
                                            machine_id: remote.machine_id.clone(),
                                            ssh_destination: ssh.ssh_destination.clone(),
                                            remote_home: ssh.remote_home.clone(),
                                        },
                                        argv: ssh.ssh_args.clone(),
                                        reader: None,
                                    };
                                    let (first, saved) = self
                                        .keep_ssh(saved, &remote.name, Some(&remote.machine_id))
                                        .map_err(api::project_error)?;
                                    (first, Some(saved))
                                }
                                _ => {
                                    let first = blocking_in_place(|| {
                                        self.records
                                            .store()
                                            .remember_machine(&remote.machine_id, &remote.name)
                                    })
                                    .map_err(|error| {
                                        api::project_error(ErrorBody::internal(error))
                                    })?;
                                    (first, None)
                                }
                            };
                            Ok((first, saved, changing))
                        },
                    )
                    .await
            }
        }
        .map_err(|error| anyhow::anyhow!("{}", error.message))
    }

    /// Derives the caller from the local connection's accepted identity.
    pub(crate) fn local_caller(&self, client: &Client) -> Result<wire::Caller, ErrorBody> {
        use wire::Caller;
        let machine_id = self.records.machine_id().to_owned();
        match client.kind {
            wire::ClientKind::Terminal => Ok(Caller::Terminal { machine_id }),
            wire::ClientKind::Ide => Ok(Caller::Ide { machine_id }),
            _ => Err(ErrorBody::refused("This connection has no verified caller")),
        }
    }

    fn saved_ssh(&self) -> Result<Vec<SavedSsh>, ErrorBody> {
        blocking_in_place(|| self.records.store().saved_ssh()).map_err(ErrorBody::internal)
    }

    pub(crate) fn restore_machine_connections(&self) -> anyhow::Result<()> {
        for saved in blocking_in_place(|| self.records.store().saved_ssh())? {
            let name = self.network.kept_name(&saved.config.machine_id);
            self.network.restore_saved_ssh(saved, name);
        }
        for (id, route) in blocking_in_place(|| self.records.store().remembered_routes())? {
            self.network.remember_route(id, route);
        }
        Ok(())
    }

    fn keep_ssh(
        &self,
        saved: SavedSsh,
        name: &str,
        expected_machine_id: Option<&str>,
    ) -> Result<(bool, SavedSsh), ErrorBody> {
        let (kept, first) = blocking_in_place(|| {
            self.records
                .store()
                .save_verified_ssh(&saved, name, expected_machine_id)
        })
        .map_err(ErrorBody::internal)?;
        if kept.config != saved.config || kept.argv != saved.argv {
            return Err(ErrorBody::refused(format!(
                "This machine already has a saved SSH connection through {}",
                kept.config.ssh_destination
            )));
        }
        Ok((first, kept))
    }

    fn publish_machine_table(&self) {
        let _ = self.machine_views.send(());
    }

    pub(crate) fn public_machines(&self) -> Result<Vec<wire::MachineInfo>, ErrorBody> {
        self.machine_roster(false)
    }

    pub(crate) fn machine_roster(
        &self,
        disclose_ssh: bool,
    ) -> Result<Vec<wire::MachineInfo>, ErrorBody> {
        let last_contact = blocking_in_place(|| self.records.store().machine_last_seen())
            .map_err(ErrorBody::internal)?;
        let mut rows = if disclose_ssh {
            self.network.machines_for_person()
        } else {
            self.network.machines()
        };
        let visible = identities(&rows);
        for row in &mut rows {
            row.selector = machine_address_part(&row.machine_id, &visible)?;
            if row.last_seen.is_none() {
                row.last_seen = last_contact.get(&row.machine_id).cloned();
            }
        }
        Ok(rows)
    }

    pub(crate) fn machine_identities(&self) -> Result<Vec<MachineIdentity>, ErrorBody> {
        Ok(identities(&self.network.machines()))
    }

    pub(crate) fn agent_addresses(&self) -> Result<AgentAddresses, ErrorBody> {
        Ok(AgentAddresses {
            visible: self.machine_identities()?,
            selectors: HashMap::new(),
        })
    }

    pub(crate) fn machine_address_part(&self, machine_id: &str) -> Result<String, ErrorBody> {
        let visible = self.machine_identities()?;
        machine_address_part(machine_id, &visible)
    }

    pub(crate) fn agent_address(&self, reference: &AgentRef) -> Result<String, ErrorBody> {
        let machine = self.machine_address_part(&reference.machine_id)?;
        Ok(addresses::format_agent_address(
            &reference.agent_id,
            &machine,
        ))
    }

    pub(crate) fn select_machine(
        &self,
        selector: MachineSelector<'_>,
    ) -> Result<wire::MachineInfo, ErrorBody> {
        let machines = self.network.machines();
        let mut visible = identities(&machines);
        let mut found: Vec<_> = machines
            .into_iter()
            .filter(|machine| {
                selector.matches(&MachineIdentity {
                    machine_id: machine.machine_id.clone(),
                    name: machine.name.clone(),
                })
            })
            .collect();
        if found.is_empty() {
            // A selector can name a machine seen before by any of its kept names, so this reads
            // them all rather than one by ID through `Network::kept_name`.
            let known = blocking_in_place(|| self.records.store().known_machine_names())
                .map_err(ErrorBody::internal)?;
            found.extend(known.into_iter().filter_map(|(machine_id, name)| {
                let identity = MachineIdentity { machine_id, name };
                if !visible
                    .iter()
                    .any(|machine| machine.machine_id == identity.machine_id)
                {
                    visible.push(identity.clone());
                }
                selector
                    .matches(&identity)
                    .then(|| offline_machine(identity))
            }));
        }
        match found.len() {
            0 => Err(ErrorBody::new(
                Reason::NotFound,
                "No machine matches that address",
            )),
            1 => Ok(found.remove(0)),
            _ => {
                let mut error = ErrorBody::new(
                    Reason::AmbiguousReference,
                    "Multiple machines match that address",
                );
                for machine in found {
                    if let Ok(selector) = machine_address_part(&machine.machine_id, &visible) {
                        error.data.candidates.push(selector);
                    }
                    let mut row = machine_query_result(machine, MachineQueryStatus::Unavailable);
                    project_machine_query(&mut row, &visible);
                    error.data.machines.push(row);
                }
                Err(error)
            }
        }
    }

    /// Opens the route to `machine_id`, waking a sleeping machine with the Facade Framework it has.
    /// It never installs or upgrades Facade Framework there: every operation but a start and a
    /// resume onto that machine ([`Self::ensure_route_to_run`]) only wakes.
    pub(crate) async fn ensure_machine_route(
        &self,
        machine_id: &str,
        caller: &wire::Caller,
    ) -> Result<(), ErrorBody> {
        facade_base::perf_mark!("c6.route.begin", machine_id);
        let route = self.network.wake_installed_route(machine_id, caller).await;
        facade_base::perf_mark!("c6.route.ready", machine_id);
        route.map_err(|error| self.machine_failure(machine_id, api::received_error(error)))
    }

    /// As [`Self::ensure_machine_route`] for what makes an agent run on `machine_id`, a start
    /// there or a resume onto it: over a direct connection, it installs Facade Framework where it
    /// is missing or upgrades it where it is older. A machine on the way only wakes.
    pub(crate) async fn ensure_route_to_run(
        &self,
        machine_id: &str,
        caller: &wire::Caller,
    ) -> Result<(), ErrorBody> {
        self.network
            .ensure_route(machine_id, caller)
            .await
            .map_err(|error| self.machine_failure(machine_id, api::received_error(error)))
    }

    /// The network names an unreachable machine as it was last seen where it builds the error
    /// from the machine's identity; an error it built before it knew the name, from the live
    /// table alone, gets that kept name here.
    fn named_machine(&self, machine_id: &str, mut error: ErrorBody) -> ErrorBody {
        if !error.message.contains(machine_id) {
            return error;
        }
        let Some(name) = self.network.kept_name(machine_id) else {
            return error;
        };
        error.message = error.message.replace(machine_id, &name);
        if let Some(failure) = error.data.unavailable.as_mut()
            && let Some(machine) = failure.machine.as_mut()
            && machine.machine_id == machine_id
        {
            machine.name = name;
        }
        error
    }

    pub(crate) fn machine_failure(&self, machine_id: &str, error: ErrorBody) -> ErrorBody {
        let mut error = self.named_machine(machine_id, error);
        if error.data.machines.is_empty() {
            let machines = self.network.machines();
            let visible = identities(&machines);
            let machine = machines
                .into_iter()
                .find(|machine| machine.machine_id == machine_id)
                .unwrap_or_else(|| {
                    let identity = error
                        .data
                        .unavailable
                        .as_ref()
                        .and_then(|failure| failure.machine.as_ref())
                        .filter(|machine| machine.machine_id == machine_id)
                        .cloned()
                        .unwrap_or_else(|| MachineIdentity {
                            machine_id: machine_id.to_owned(),
                            name: self
                                .network
                                .kept_name(machine_id)
                                .unwrap_or_else(|| machine_id.to_owned()),
                        });
                    offline_machine(identity)
                });
            let mut row = machine_query_result(machine, machine_query_failure(&error));
            project_machine_query(&mut row, &visible);
            row.error = Some(error.message.clone());
            error.data.machines.push(row);
        }
        error
    }

    /// SEC-36, SEC-37: a removal with a scope. The other machine is asked over the saved
    /// connection first, then the connection here goes whatever it answered, and with
    /// `bidirectional` its SSH authorization here. Once begun it runs to its end, also where the
    /// caller leaves: the other machine cannot be unasked.
    pub(crate) async fn remove_machine_with_scope(
        &self,
        mut args: wire::MachineRemoveArgs,
        scope: wire::RemovalScope,
    ) -> Result<wire::MachineRemoveResult, ErrorBody> {
        if args.keep_authorization {
            return Err(ErrorBody::invalid_argument(
                "Keep_authorization cannot be given with a scope",
            ));
        }
        let (id, _, _) = match self.removal_target(&args) {
            // SEC-37: a full ID that nothing here names any more can still have key lines here.
            Err(error)
                if scope == wire::RemovalScope::Bidirectional
                    && error.data.reason == Reason::NotFound
                    && is_uuid_v4(&args.machine.to_ascii_lowercase()) =>
            {
                args.expected_machine_id = Some(args.machine.to_ascii_lowercase());
                self.removal_target(&args)?
            }
            target => target?,
        };
        let saved = blocking_in_place(|| self.records.store().saved_ssh())
            .map_err(ErrorBody::internal)?
            .into_iter()
            .find(|saved| saved.config.machine_id == id);
        let there = match saved {
            Some(saved) => {
                let login = wire::SshTransport {
                    ssh_destination: saved.config.ssh_destination,
                    ssh_args: saved.argv,
                    remote_home: saved.config.remote_home,
                };
                let remove_over_ssh = self.remove_over_ssh;
                let (machine_id, local_id) = (id.clone(), self.records.machine_id().to_owned());
                let asking = tokio::task::spawn_blocking(move || {
                    remove_over_ssh(&login, &machine_id, &local_id, scope)
                });
                Some(asking.await.map_err(ErrorBody::internal)?)
            }
            None => None,
        };
        // The record that was asked about, even where its name has changed since.
        args.expected_machine_id = Some(id);
        args.keep_authorization = scope == wire::RemovalScope::Plain;
        let unseen_too = scope == wire::RemovalScope::Bidirectional;
        let (mut removed, authorization) = self.remove_machine(args, unseen_too).await?;
        removed.there = there;
        removed.authorization =
            (scope == wire::RemovalScope::Bidirectional).then_some(authorization);
        Ok(removed)
    }

    /// The machine a `machine.remove` names: its ID, its name, and whether it is known here.
    fn removal_target(
        &self,
        args: &wire::MachineRemoveArgs,
    ) -> Result<(String, String, bool), ErrorBody> {
        let (id, name, known) = if let Some(id) = args.expected_machine_id.clone() {
            if !is_uuid_v4(&id) {
                return Err(ErrorBody::invalid_argument(
                    "Expected_machine_id must be a full machine ID",
                ));
            }
            let known = self.network.kept_name(&id);
            let name = known.clone().unwrap_or_else(|| id.clone());
            (id, name, known.is_some())
        } else {
            let target = self.select_machine(machine_selector(&args.machine)?)?;
            (target.machine_id, target.name, true)
        };
        if id == self.records.machine_id() {
            return Err(self.machine_failure(
                &id,
                ErrorBody::invalid_argument("Cannot remove the local machine"),
            ));
        }
        Ok((id, name, known))
    }

    /// Removes the saved connection to a machine and, SEC-36, revokes the Facade Framework SSH
    /// authorization this account gave it: the `# facade:<name>:<ID>` lines of its
    /// authorized_keys. A machine known here that has no saved connection still has its lines
    /// revoked, and the result then carries no transport; a machine never seen here is refused
    /// unless `unseen_too`.
    pub(crate) async fn remove_machine(
        &self,
        args: wire::MachineRemoveArgs,
        unseen_too: bool,
    ) -> Result<(wire::MachineRemoveResult, wire::RemovalStep), ErrorBody> {
        let _changing = self.machine_changes.lock().await;
        let (id, name, known) = self.removal_target(&args)?;
        let machine_id = &id;
        let live = self
            .network
            .machines()
            .into_iter()
            .find(|machine| machine.machine_id == *machine_id);
        let known = known || live.is_some();
        let name = live.map_or(name, |machine| machine.name);
        let saved = blocking_in_place(|| self.records.store().delete_connection(machine_id))
            .map_err(ErrorBody::internal)?;
        if saved.is_none() && !known && !unseen_too {
            return Err(self.machine_failure(
                machine_id,
                ErrorBody::new(
                    Reason::NotFound,
                    "This machine has no saved connection to remove",
                ),
            ));
        }
        if saved.is_some() {
            self.network.remove_saved(machine_id);
        }
        // SEC-36: a caller that handles the authorization itself keeps the daemon off the file.
        let authorization = if args.keep_authorization {
            wire::RemovalStatus::Absent.into()
        } else {
            self.revoke_ssh_authorization(machine_id, &name)
        };
        let route = self
            .network
            .machines()
            .into_iter()
            .find(|machine| machine.machine_id == *machine_id)
            .and_then(|machine| machine.route);
        let reachable = route.is_some();
        let via = route
            .filter(|route| route.len() > 1)
            .and_then(|route| self.machine_address_part(&route[0]).ok());
        self.publish_machine_table();
        let removed = wire::MachineRemoveResult {
            machine_id: id.clone(),
            name: Some(name),
            transport: saved.map(|saved| wire::SshTransport {
                ssh_destination: saved.config.ssh_destination,
                ssh_args: saved.argv,
                remote_home: saved.config.remote_home,
            }),
            reachable,
            via,
            there: None,
            authorization: None,
        };
        Ok((removed, authorization))
    }

    /// SEC-36: revokes the lines this account's authorized_keys keeps for `machine_id`, under the
    /// file's own lock, replacing the file whole with its permissions kept. An Administrators file
    /// that requires elevation reports that separately from other failures (SEC-33).
    fn revoke_ssh_authorization(&self, machine_id: &str, name: &str) -> wire::RemovalStep {
        let revoked = blocking_in_place(|| {
            let file = facade_base::ssh::authorization_file()?;
            let revoked = file.revoke_peer(machine_id)?;
            Ok::<_, anyhow::Error>((revoked, file.path().to_owned()))
        });
        match revoked {
            Ok((true, path)) => {
                crate::records::log(
                    "info",
                    &format!(
                        "revoked the SSH authorization of machine {name} ({machine_id}) in {}",
                        path.display()
                    ),
                );
                wire::RemovalStatus::Removed.into()
            }
            Ok((false, _)) => wire::RemovalStatus::Absent.into(),
            Err(error) => {
                crate::records::log(
                    "warn",
                    &format!(
                        "could not revoke the SSH authorization of machine {name} ({machine_id}): {error:#}"
                    ),
                );
                if error.is::<AuthorizationRequiresAdministrator>() {
                    wire::RemovalStatus::RequiresAdministrator.into()
                } else {
                    wire::RemovalStep {
                        status: wire::RemovalStatus::Failed,
                        reason: Some(format!("{error:#}")),
                    }
                }
            }
        }
    }

    pub(crate) async fn rename_local_machine(
        &self,
        name: String,
    ) -> Result<wire::MachineRenameResult, ErrorBody> {
        if !is_machine_name(&name) {
            return Err(ErrorBody::invalid_argument(
                "A machine name must start with a lowercase letter or digit and contain only lowercase letters, digits, and hyphens",
            ));
        }
        let _changing = self.machine_changes.lock().await;
        let previous_name = self
            .network
            .machines()
            .into_iter()
            .find(|machine| machine.machine_id == self.records.machine_id())
            .map(|machine| machine.name);
        blocking_in_place(|| self.records.store().rename_machine(&name))
            .map_err(ErrorBody::internal)?;
        self.network.rename_local(name.clone());
        Ok(wire::MachineRenameResult {
            machine_id: self.records.machine_id().to_owned(),
            name,
            previous_name,
        })
    }
}

pub(crate) fn project_machine_query(row: &mut MachineQueryResult, visible: &[MachineIdentity]) {
    row.selector = machine_address_part(&row.machine_id, visible)
        .unwrap_or_else(|_| addresses::full_machine_id(&row.machine_id));
    row.short_id =
        addresses::display_machine_id(&row.machine_id, visible).unwrap_or_else(|_| "-".into());
}

fn checked_ssh_args(destination: &str, argv: Vec<String>) -> Result<Vec<String>, ErrorBody> {
    let argv = if argv.is_empty() {
        vec![destination.to_owned()]
    } else {
        argv
    };
    let parsed = parse_ssh_destination(&argv)
        .map_err(|error| ErrorBody::invalid_argument(error.to_string()))?;
    if parsed != destination {
        return Err(ErrorBody::invalid_argument(
            "SSH arguments name a different destination",
        ));
    }
    Ok(argv)
}

pub(crate) fn machine_address_part(
    machine_id: &str,
    visible: &[MachineIdentity],
) -> Result<String, ErrorBody> {
    let unnamed = MachineIdentity {
        machine_id: machine_id.to_owned(),
        name: String::new(),
    };
    let target = visible
        .iter()
        .find(|entry| entry.machine_id == machine_id)
        .unwrap_or(&unnamed);
    addresses::display_machine_selector(target, visible).map_err(|error| {
        ErrorBody::new(
            Reason::AmbiguousReference,
            format!("{error}; use the CLI command 'facade machine rename <MACHINE> <NAME>' to assign a unique machine name"),
        )
    })
}

pub(crate) fn identities(rows: &[wire::MachineInfo]) -> Vec<MachineIdentity> {
    rows.iter()
        .map(|row| MachineIdentity {
            machine_id: row.machine_id.clone(),
            name: row.name.clone(),
        })
        .collect()
}

pub(crate) fn offline_machine(identity: MachineIdentity) -> wire::MachineInfo {
    wire::MachineInfo {
        short_id: facade_base::address::short_machine_id(&identity.machine_id),
        selector: addresses::full_machine_id(&identity.machine_id),
        state: wire::MachineState::Unreachable,
        last_seen: None,
        ssh_error: None,
        machine_id: identity.machine_id,
        name: identity.name,
        boot_id: None,
        build: None,
        route: None,
        connections: Vec::new(),
    }
}
