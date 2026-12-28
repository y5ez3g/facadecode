//! Guests: the agents Facade Framework did not start but lists. An MCP client that reaches Facade
//! Framework's server joins as a Guest. Facade Framework knows it by its relay process, the
//! `facade-mcp` it started, which lasts as long as the client is there.
//!
//! `presence` assigns each Guest a number and a name and adds it to the agent list. [`Guests`]
//! keeps Guest records in memory and uses [`GuestTable`] to store them in the `guests` table. After
//! a restart, the daemon recovers a relay Guest only if the same relay process is still running.
//! The Guest keeps its number, inbox and YOLO setting. The relay supplies its environment again
//! when it reconnects.
//!
//! This module never calls another island while holding the Guest list lock. An inbox read in `bus`
//! can acquire the Guest list lock while holding the delivery lock.

mod presence;
mod roster;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use facade_base::model::error::ErrorBody;
use facade_base::process::{self, Presence, ProcessIdentity, ProcessState};
use facade_base::task::blocking_in_place;
use facade_base::{
    model::agent::{ManagedAgent, ManagedAgentState, StateDetail, StateReason, ToolsState},
    model::machine::location_id,
};

use crate::records::{GuestRecord, GuestTable, log};

use roster::Roster;

/// A relay process: its pid and birth together belong to it alone.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RelayProcess {
    pub(crate) pid: u32,
    pub(crate) birth: String,
}

/// A guest's verified relay and the details it supplied on this connection.
pub(crate) struct GuestJoin {
    pub(crate) process: RelayProcess,
    pub(crate) app: Option<String>,
    /// The relay's directory for display.
    pub(crate) cwd: Option<String>,
    pub(crate) env: BTreeMap<String, String>,
    /// Whether the relay has previously connected to a daemon.
    pub(crate) reconnect: bool,
}

impl GuestJoin {
    /// The card and row for a relay joining for the first time, with this machine's current YOLO.
    pub(crate) fn info(&self, id: &str, name: &str) -> (ManagedAgent, GuestRecord) {
        joined(
            id,
            name,
            self.app.as_deref().unwrap_or(ANY_CLIENT),
            &member_session(&self.process),
            self.cwd.clone().unwrap_or_default(),
        )
    }
}

/// The kept guests a daemon started anew found.
#[derive(Default)]
pub(super) struct Restored {
    /// The records the daemon can list again.
    pub(super) listed: Vec<ManagedAgent>,
    /// Those that ended while no daemon ran: the daemon deletes them with their inbox.
    pub(super) ended: Vec<GuestRecord>,
}

/// The guests listed.
pub(super) struct Guests {
    roster: Arc<Mutex<Roster>>,
    /// Held while a relay joins, so that it gets one guest record.
    joining: tokio::sync::Mutex<()>,
    table: GuestTable,
}

/// The client name a member takes where its own is missing or not a name Facade Framework lists.
const ANY_CLIENT: &str = "mcp";

impl Guests {
    pub(super) fn new(guests: GuestTable) -> Guests {
        Guests {
            roster: Arc::default(),
            joining: tokio::sync::Mutex::new(()),
            table: guests,
        }
    }

    /// Held by the daemon while it joins a session.
    async fn joining(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.joining.lock().await
    }

    /// Commits a guest's record before the daemon lists it.
    fn keep_member(&self, record: &GuestRecord) -> Result<(), ErrorBody> {
        blocking_in_place(|| self.table.keep_guest(record)).map_err(ErrorBody::internal)
    }

    /// The environment of guest `id`, as its relay gave it.
    pub(super) fn environment(&self, id: &str) -> Option<BTreeMap<String, String>> {
        self.roster.lock().unwrap().environments.get(id).cloned()
    }

    /// Restores the guests whose relay is still running.
    pub(super) fn restore(&self) -> anyhow::Result<Restored> {
        let started = process::boot_time().map(facade_base::time::iso_time);
        let mut restored = Restored::default();
        for record in blocking_in_place(|| self.table.guests())? {
            let rebooted = started
                .as_deref()
                .is_some_and(|started| record.heard_at.as_str() < started);
            let running = match member_process(&record.session) {
                Some(relay) if !rebooted => {
                    blocking_in_place(|| process::presence(&relay))? != Presence::Ended
                }
                _ => false,
            };
            if !running {
                log(
                    "info",
                    &format!("#{} ended: its relay ended", record.agent_id),
                );
                restored.ended.push(record);
                continue;
            }
            restored.listed.push(guest_info(&record));
            self.roster
                .lock()
                .unwrap()
                .members
                .insert(record.session, record.agent_id);
        }
        Ok(restored)
    }

    /// The member whose relay is `relay`.
    fn member_of(&self, relay: &RelayProcess) -> Option<String> {
        self.roster
            .lock()
            .unwrap()
            .members
            .get(&member_session(relay))
            .cloned()
    }

    /// Updates the Guest's environment with the one in `join` and returns the Guest's ID. Returns
    /// `None` if the relay has no Guest.
    fn rejoin(&self, join: &GuestJoin) -> Option<String> {
        let mut roster = self.roster.lock().unwrap();
        let id = roster.members.get(&member_session(&join.process))?.clone();
        roster.environments.insert(id.clone(), join.env.clone());
        Some(id)
    }

    /// Associates a new Guest with its verified relay and the relay's environment. If `disconnected`
    /// is set, returns `false` without changing the Guest list.
    fn register_join(&self, id: &str, join: &GuestJoin, disconnected: &AtomicBool) -> bool {
        let mut roster = self.roster.lock().unwrap();
        // `RelayConnection::ended()` sets the flag before looking up the Guest under this same lock.
        // Either this check sees the flag or `ended()` finds the registered Guest.
        if disconnected.load(Ordering::Relaxed) {
            return false;
        }
        roster
            .members
            .insert(member_session(&join.process), id.to_string());
        roster.environments.insert(id.to_string(), join.env.clone());
        true
    }

    /// Lets go of the member whose relay is `relay`: the member it was, if any.
    fn end_member(&self, relay: &RelayProcess) -> Option<String> {
        self.roster
            .lock()
            .unwrap()
            .end_member(&member_session(relay))
    }
}

/// The YOLO a guest takes from this machine's settings when it joins. If the settings cannot be
/// read, the guest reaches only its own tree.
fn guest_yolo() -> bool {
    match blocking_in_place(facade_base::settings::read) {
        Ok(settings) => settings.yolo,
        Err(problems) => {
            log(
                "warn",
                &format!(
                    "{problems}; a guest joining now can reach only its start chain: the guest and all agents started under it"
                ),
            );
            false
        }
    }
}

/// A guest as it joins, with a creation tree of its own and this machine's current YOLO.
fn joined(
    id: &str,
    name: &str,
    cli: &str,
    session: &str,
    cwd: String,
) -> (ManagedAgent, GuestRecord) {
    let now = facade_base::time::iso_now();
    let record = GuestRecord {
        agent_id: id.to_string(),
        name: name.to_string(),
        cli: cli.to_string(),
        session: session.to_string(),
        cwd,
        created_at: now.clone(),
        heard_at: now,
        yolo: guest_yolo(),
    };
    (guest_info(&record), record)
}

fn guest_info(record: &GuestRecord) -> ManagedAgent {
    ManagedAgent {
        address: None,
        label: None,
        unreachable: false,
        agent_id: record.agent_id.clone(),
        name: record.name.clone(),
        cli: record.cli.clone(),
        machine_id: String::new(),
        location_id: location_id(&record.cwd),
        cwd: record.cwd.clone(),
        pid: None,
        process: ProcessState::Running,
        cols: None,
        rows: None,
        created_at: record.created_at.clone(),
        creator: None,
        creator_machine_id: None,
        root: record.agent_id.clone(),
        root_machine_id: None,
        yolo: record.yolo,
        exit: None,
        session: Some(record.session.clone()),
        state: ManagedAgentState::Unknown,
        state_detail: Some(StateDetail {
            reason: Some(StateReason::NotShown),
            ..StateDetail::default()
        }),
        said: None,
        tools_state: ToolsState::NotInjected,
        tools_reason: None,
        guest: true,
    }
}

/// The session a member's record names: its relay process.
fn member_session(relay: &RelayProcess) -> String {
    format!("{}{}-{}", roster::MEMBER_PREFIX, relay.pid, relay.birth)
}

/// The process identity stored in a relay guest's session.
fn member_process(session: &str) -> Option<ProcessIdentity> {
    let (pid, birth) = session
        .strip_prefix(roster::MEMBER_PREFIX)?
        .split_once('-')?;
    let pid = pid.parse().ok()?;
    if pid == 0 || birth.is_empty() {
        return None;
    }
    Some(ProcessIdentity {
        pid,
        birth: birth.to_string(),
    })
}
