//! Manages the store and local agent list. Tracks work that keeps the daemon running.

mod agents;
mod catalog;
mod lifecycle;
mod store;
pub(crate) mod time_limits;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use facade_base::model::agent::AgentsUpdate;
use facade_base::model::error::ErrorBody;
use tokio::sync::broadcast;

pub(crate) use agents::{
    AgentHandle, MAX_QUEUED_AGENT_CHANGES, StopAnswer, StopTicket, StoppedRun, trimmed,
};
pub(crate) use catalog::{catalog, cli_if_valid, renews_unsaved_session};
pub(crate) use lifecycle::{
    Lifecycle, LifecycleActivity, MAX_LOG_LINES, RelayLink, Work, WorkGuard, last_lines, log,
    prune, remove_endpoints_and_exit,
};
#[cfg(feature = "perf")]
pub(crate) use store::perf_number;
pub(crate) use store::{
    AgentRecord, CommandRequest, CreationSource, Gone, GuestRecord, GuestTable, InboxPage,
    InitialLaunch, Kept, KeptMessage, LaunchDetails, MachineObservation, MessageTable,
    NativeRelayBinding, NativeRelayTable, RelayRunRecord, RemovalCause, RequestId, SavedConnection,
    SavedReader, SavedSsh, SendRoute, SendRouteBinding, Settlement, StartKey, Store, Withdrawal,
    number_of,
};

pub use store::saved;

/// The local machine's ID, store, agent list and lifecycle state.
pub(crate) struct Records {
    machine_id: String,
    store: Arc<Store>,
    lifecycle: Arc<Lifecycle>,
    /// Managed agents and Guests on this machine, indexed by agent ID. See `daemon.md` for the lock
    /// order (ARCH-5).
    agents: Mutex<HashMap<String, AgentHandle>>,
    /// Changes for clients following the `agents` topic.
    changes: broadcast::Sender<AgentsUpdate>,
    /// Names held by starts and renames until the record is listed or the operation fails.
    reserved: Mutex<HashMap<String, usize>>,
    /// IDs of agents whose records this version cannot read.
    unreadable: Mutex<HashSet<String>>,
}

impl Records {
    /// Creates the records for `machine_id` with the given `store` and an empty agent list.
    pub(crate) fn new(machine_id: String, store: Arc<Store>) -> Records {
        Records {
            machine_id,
            lifecycle: Lifecycle::new(),
            agents: Mutex::default(),
            changes: broadcast::channel(MAX_QUEUED_AGENT_CHANGES).0,
            reserved: Mutex::default(),
            unreadable: Mutex::default(),
            store,
        }
    }

    pub(crate) fn machine_id(&self) -> &str {
        &self.machine_id
    }

    pub(crate) fn store(&self) -> &Arc<Store> {
        &self.store
    }

    pub(crate) fn lifecycle(&self) -> &Arc<Lifecycle> {
        &self.lifecycle
    }
}

/// Runs blocking work on a blocking worker; a failure is an internal error.
pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, ErrorBody> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(ErrorBody::internal)?
        .map_err(ErrorBody::internal)
}
