//! Keeps a native relay with its original run across daemon replacement (SEC-25).

use std::collections::HashMap;
use std::sync::Mutex;

use facade_base::model::error::ErrorBody;
use facade_base::process::{self, ProcessIdentity};

use crate::control::RelayProcess;
use crate::records::NativeRelayTable;
use facade_kernel::runtime::RunIdentity;

#[derive(Default)]
struct LegacyRuns {
    by_process: HashMap<ProcessIdentity, Vec<String>>,
    depth: usize,
}

pub(in crate::access) struct Bindings {
    table: NativeRelayTable,
    legacy: Mutex<LegacyRuns>,
}

impl Bindings {
    pub(in crate::access) fn new(table: NativeRelayTable) -> Self {
        Self {
            table,
            legacy: Mutex::default(),
        }
    }

    pub(super) fn table(&self) -> &NativeRelayTable {
        &self.table
    }

    pub(super) fn remember(
        &self,
        relay: &RelayProcess,
        run: &RunIdentity,
    ) -> Result<(), ErrorBody> {
        let relay = ProcessIdentity {
            pid: relay.pid,
            birth: relay.birth.clone(),
        };
        let saved = self
            .table
            .keep(
                &relay,
                &crate::records::NativeRelayBinding {
                    agent_id: run.agent_id.clone(),
                    process: run.process.clone(),
                },
            )
            .map_err(|_| crate::access::relays::native_session_mismatch())?;
        saved
            .then_some(())
            .ok_or_else(crate::access::relays::native_session_mismatch)
    }

    /// The keeper and the old committed run record already agreed on this process. Index it
    /// before serving relays, so an old relay needs only to look up its observed ancestors.
    pub(in crate::access) fn remember_legacy_run(
        &self,
        agent_id: &str,
        process: &ProcessIdentity,
        rule: Option<&str>,
    ) {
        if !self.predates_migration(process) {
            return;
        }
        let Some(chain) = crate::records::cli_if_valid(rule)
            .and_then(facade_kernel::interface::catalog::Cli::native_relay_chain)
        else {
            return;
        };
        let mut legacy = self.legacy.lock().unwrap();
        legacy.depth = legacy.depth.max(chain.len() + 1);
        legacy
            .by_process
            .entry(process.clone())
            .or_default()
            .push(agent_id.to_owned());
    }

    pub(super) fn legacy_candidates(
        &self,
        ancestry: &mut Ancestry,
    ) -> Vec<(String, ProcessIdentity)> {
        if !self.predates_migration(&ancestry.relay) {
            return Vec::new();
        }
        let depth = self.legacy.lock().unwrap().depth;
        ancestry.read_through(depth);
        let legacy = self.legacy.lock().unwrap();
        ancestry
            .parents
            .iter()
            .filter_map(|process| {
                legacy
                    .by_process
                    .get(process)
                    .map(|agents| (process, agents))
            })
            .flat_map(|(process, agents)| {
                agents.iter().map(move |id| (id.clone(), process.clone()))
            })
            .collect()
    }

    fn predates_migration(&self, process: &ProcessIdentity) -> bool {
        self.table
            .cutoff()
            .is_some_and(|cutoff| process::born_before(&process.birth, cutoff))
    }

    pub(in crate::access) fn sweep(&self) {
        // If the store is unavailable, keep the rows for the next sweep.
        let _ = self.table.sweep();
    }
}

/// A proof reads each link of the live ancestor chain once, even if several rules inspect it.
pub(super) struct Ancestry {
    pub(super) relay: ProcessIdentity,
    pub(super) parents: Vec<ProcessIdentity>,
    reached_end: bool,
}

impl Ancestry {
    pub(super) fn new(relay: &RelayProcess) -> Self {
        Self {
            relay: ProcessIdentity {
                pid: relay.pid,
                birth: relay.birth.clone(),
            },
            parents: Vec::new(),
            reached_end: false,
        }
    }

    pub(super) fn read_through(&mut self, depth: usize) {
        while self.parents.len() < depth && !self.reached_end {
            let child = self.parents.last().unwrap_or(&self.relay);
            if let Ok(Some(parent)) = process::parent_identity(child) {
                self.parents.push(parent);
            } else {
                self.reached_end = true;
            }
        }
    }
}
