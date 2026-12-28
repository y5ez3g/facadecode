//! Keeps a native relay with its original run across daemon replacement (SEC-25).

use std::collections::HashMap;
use std::sync::Mutex;

use facade_base::model::error::ErrorBody;
use facade_base::process::{self, ProcessIdentity};

use crate::control::RelayProcess;
use crate::records::NativeRelayTable;
use facade_kernel::runtime::RunIdentity;

/// Agent IDs for runs that predate relay bindings, grouped by the identity of each run's CLI
/// process.
type LegacyRuns = HashMap<ProcessIdentity, Vec<String>>;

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
    pub(in crate::access) fn remember_legacy_run(&self, agent_id: &str, process: &ProcessIdentity) {
        if self.predates_migration(process) {
            let mut legacy = self.legacy.lock().unwrap();
            let agents = legacy.entry(process.clone()).or_default();
            agents.push(agent_id.to_owned());
        }
    }

    pub(super) fn legacy_candidates(
        &self,
        ancestry: &mut Ancestry,
    ) -> Vec<(String, ProcessIdentity)> {
        if !self.predates_migration(&ancestry.relay) {
            return Vec::new();
        }
        while ancestry.read_next() {}
        let legacy = self.legacy.lock().unwrap();
        ancestry
            .parents
            .iter()
            .filter_map(|process| legacy.get(process).map(|agents| (process, agents)))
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

/// The relay's live ancestry. The daemon reads each link at most once per check, even when it
/// checks several candidate runs.
pub(super) struct Ancestry {
    pub(super) relay: ProcessIdentity,
    /// The ancestors found so far, starting with the relay's parent.
    pub(super) parents: Vec<ProcessIdentity>,
    reached_end: bool,
    /// The chain ended because the system could not read the next parent.
    unreadable: bool,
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
            unreadable: false,
        }
    }

    /// Returns the index of the ancestor with `pid` in `parents`, or `None` if no ancestor matches.
    /// Stops reading the chain at the first match.
    pub(super) fn position(&mut self, pid: u32) -> Option<usize> {
        let mut at = 0;
        while at < self.parents.len() || self.read_next() {
            if self.parents[at].pid == pid {
                return Some(at);
            }
            at += 1;
        }
        None
    }

    /// Whether the chain of parent processes includes `pid` or could not be read in full.
    pub(super) fn may_include(&mut self, pid: u32) -> bool {
        self.position(pid).is_some() || self.unreadable
    }

    /// Reads the next parent and appends it to `parents`. Returns `false` if no further parent can
    /// be read.
    fn read_next(&mut self) -> bool {
        if !self.reached_end {
            let child = self.parents.last().unwrap_or(&self.relay);
            match process::parent_identity(child) {
                Ok(Some(parent)) => self.parents.push(parent),
                end => {
                    self.reached_end = true;
                    self.unreadable = end.is_err();
                }
            }
        }
        !self.reached_end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks that the search finds a CLI process at any depth in the relay's ancestry, stops at
    /// the match and excludes the relay itself (SEC-25).
    #[test]
    fn a_run_is_found_anywhere_above_its_relay() {
        let own = process::own_identity().unwrap();
        let relay = RelayProcess {
            pid: own.pid,
            birth: own.birth.clone(),
        };
        let mut ancestry = Ancestry::new(&relay);
        assert_eq!(ancestry.position(own.pid), None, "the relay itself");
        assert_eq!(ancestry.may_include(own.pid), ancestry.unreadable);
        let all = ancestry.parents.clone();
        assert_eq!(
            all.first(),
            process::parent_identity(&own).unwrap().as_ref()
        );
        for (at, process) in all.iter().enumerate() {
            let mut fresh = Ancestry::new(&relay);
            assert_eq!(fresh.position(process.pid), Some(at));
            assert_eq!(fresh.parents, all[..=at], "nothing above it is read");
            assert_eq!(ancestry.position(process.pid), Some(at));
            assert!(ancestry.may_include(process.pid));
        }
        ancestry.unreadable = true;
        assert!(ancestry.may_include(own.pid), "the rest is not known");
    }
}
