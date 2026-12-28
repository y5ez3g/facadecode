//! Starts, resumes, stops, renames and removes agents. Tracks each run.

// Starting and resuming agents.
mod launch;
mod locations;
mod resume;
mod start;
mod startup_slots;

// Tracking, recovering and stopping runs.
mod runs;
mod stop;

// Guests, the agents that Facade Framework did not start.
mod guests;

pub(crate) use guests::{GuestJoin, RelayProcess};
pub(crate) use launch::{check_size, launch_environment};
pub(crate) use runs::RecoveryProgress;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use facade_base::api_v1::{ApiVersion, daemon as wire};
use facade_base::model::agent::{AgentKind, ManagedAgent};
use facade_base::model::error::ErrorBody;
use facade_base::model::machine::OutsideDesktop;
use facade_base::process::ProcessState;
use facade_base::task::blocking_in_place;
use facade_kernel::runtime::{BegunPastes, RunIdentity, Runtime};
use tokio::sync::watch;

use crate::bus::Bus;
use crate::control::guests::Guests;
#[cfg(unix)]
use crate::control::launch::LoginInventory;
use crate::control::locations::Creations;
use crate::control::start::{SessionKey, StartAnswer};
use crate::control::startup_slots::StartupSlots;
use crate::control::stop::StopQueue;
use crate::network::{Network, agent_label_of};
use crate::records::{AgentHandle, LifecycleActivity, Records, StartKey, api};

/// The state and operations for starting, running and stopping agents and managing Guests on this
/// machine.
pub(crate) struct Control {
    records: Arc<Records>,
    network: Arc<Network>,
    bus: Arc<Bus>,
    runtime: Runtime,
    /// The starts under way with a request ID: a second call with the same ID waits for the
    /// first one's answer.
    starting: Mutex<HashMap<StartKey, watch::Receiver<StartAnswer>>>,
    startup_slots: Arc<StartupSlots>,
    stops: StopQueue,
    claimed_sessions: Mutex<HashMap<SessionKey, String>>,
    worktree_creations: Creations,
    guests: Guests,
    #[cfg(unix)]
    login_inventory: LoginInventory,
    /// Why this daemon runs on Windows in a login without a desktop, read as it starts; each start
    /// and resume result carries it (START-65).
    outside_desktop: Option<OutsideDesktop>,
}

impl Control {
    pub(crate) fn new(
        records: Arc<Records>,
        network: Arc<Network>,
        bus: Arc<Bus>,
        runtime: Runtime,
        outside_desktop: Option<OutsideDesktop>,
    ) -> Self {
        Self {
            starting: Mutex::default(),
            startup_slots: StartupSlots::for_machine(),
            stops: StopQueue::new(),
            claimed_sessions: Mutex::default(),
            worktree_creations: Creations::default(),
            guests: Guests::new(records.store().guest_table()),
            #[cfg(unix)]
            login_inventory: LoginInventory::default(),
            outside_desktop,
            runtime,
            records,
            network,
            bus,
        }
    }

    /// Returns the process ID and build of the last keeper to connect, even if it has since
    /// disconnected.
    pub(crate) fn keeper(&self) -> Option<wire::KeeperInfo> {
        self.runtime.keeper()
    }

    /// Lists the project files the daemon could not restore.
    pub(crate) fn project_restore_warnings(&self) -> Vec<String> {
        self.runtime.project_restore_warnings()
    }

    /// Identifies the run associated with the relay's `credential`. Returns `None` if the
    /// credential is unknown. If the run is still starting, waits for it to be listed and returns
    /// an error if it ends or the wait times out.
    pub(crate) async fn verify_credential(
        &self,
        credential: &str,
    ) -> Result<Option<RunIdentity>, ErrorBody> {
        self.runtime.verify_credential(credential).await
    }

    /// Waits up to 10 seconds in total for runs already starting. Stops waiting for a run when its
    /// agent is listed, its start fails or is canceled, or the run ends.
    pub(crate) async fn starts_settled(&self) {
        self.runtime.starts_settled().await;
    }

    /// Renames an agent and returns its record. A blank name gets a default name, as a start
    /// without one does (LIFE-9, LIFE-19).
    pub(crate) async fn rename(
        &self,
        agent: &AgentHandle,
        name: &str,
    ) -> Result<(ManagedAgent, String), ErrorBody> {
        let id = agent.id().to_string();
        let name = name.trim_matches(facade_base::model::space::is_space);
        let reserved = name.is_empty();
        let name = match name {
            "" => {
                let remote_names = self.network.running_names();
                (self.records).reserve_name(remote_names, launch::settings_names().as_deref())
            }
            name => name.to_string(),
        };
        if agent.is_guest() {
            let renamed = blocking_in_place(|| self.records.rename_guest(&id, &name));
            if reserved {
                self.records.release_name(&name);
            }
            return renamed;
        }
        let _changing = agent.lock_run_change().await;
        let previous = agent.info().name;
        let (store, saved, saving) = (self.records.store().clone(), id.clone(), name.clone());
        let renamed = api::blocking(move || store.rename(&saved, &saving)).await;
        let renamed = renamed.map(|()| agent.rename(name.clone()));
        if reserved {
            self.records.release_name(&name);
        }
        renamed.map(|info| (info, previous))
    }

    /// Returns the records and runtime for tests that start an agent in a terminal they provide.
    #[cfg(test)]
    pub(crate) fn parts(&self) -> (&Records, &Runtime) {
        (&self.records, &self.runtime)
    }
}

impl LifecycleActivity for Control {
    async fn announce_machine_sleeping(&self) {
        self.network.announce_sleeping().await;
    }

    fn holds_agents(&self) -> bool {
        (self.records.agents().iter()).any(|agent| agent.is_guest() || agent.exit().is_none())
    }

    fn runs_busy(&self) -> bool {
        self.runtime.busy()
    }

    fn unreadable_record(&self) -> Option<String> {
        self.runtime.unreadable_record()
    }

    fn writing_screens(&self) -> bool {
        self.runtime.writing_screens()
    }

    async fn close_runs(&self) {
        self.runtime.close().await;
    }

    fn running_managed_agents(&self) -> Vec<wire::AgentLabel> {
        self.records
            .agents()
            .into_iter()
            .filter_map(|agent| {
                let info = agent.info();
                if info.guest || info.process != ProcessState::Running {
                    return None;
                }
                let reference = info.reference();
                let address = self.network.agent_address(&reference).unwrap_or_else(|_| {
                    facade_base::address::format_agent_address(
                        &reference.agent_id,
                        &reference.machine_id,
                    )
                });
                let label = agent_label_of(info, address, agent.rule().is_some());
                Some(wire::AgentLabel {
                    reference: api::wire_ref(&label.reference),
                    address: label.address,
                    kind: AgentKind::Managed,
                    name: label.name,
                    cli: label.cli,
                    state: label.state,
                    resumable: label.resumable,
                })
            })
            .collect()
    }

    fn running_count(&self) -> usize {
        self.records.active_count()
    }

    fn keeper_api_version(&self) -> Option<ApiVersion> {
        self.runtime.keeper_api_version()
    }

    fn keeper_build(&self) -> Option<String> {
        self.runtime.keeper().map(|keeper| keeper.build)
    }

    async fn pause_pastes(&self) -> BegunPastes {
        self.runtime.pause_pastes().await
    }

    async fn quiesce_agents(&self, deadline: tokio::time::Instant) -> bool {
        self.runtime.quiesce(deadline).await
    }
}
