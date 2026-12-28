//! What the daemon knows of its guests in memory, under one lock: each guest's relay and environment.

use std::collections::{BTreeMap, HashMap};

/// How a member's session, its relay process, begins: `relay-<pid>-<birth>`.
pub(super) const MEMBER_PREFIX: &str = "relay-";

#[derive(Default)]
pub(super) struct Roster {
    /// Each guest's environment, by the guest's ID.
    pub(super) environments: HashMap<String, BTreeMap<String, String>>,
    /// Each member, by its session (`relay-<pid>-<birth>`).
    pub(super) members: HashMap<String, String>,
}

impl Roster {
    /// Lets go of the member of `session`: the member it was, if any.
    pub(super) fn end_member(&mut self, session: &str) -> Option<String> {
        let id = self.members.remove(session)?;
        self.environments.remove(&id);
        Some(id)
    }
}
