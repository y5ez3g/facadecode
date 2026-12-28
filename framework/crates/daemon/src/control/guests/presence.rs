//! Adds new and returning Guests to the agent list and removes their records and inboxes when they
//! leave.

use std::sync::atomic::AtomicBool;

use facade_base::model::agent::ManagedAgent;
use facade_base::model::error::ErrorBody;
use facade_base::task::blocking_in_place;
use facade_base::test_points::{gate_for_test, mark_for_test};

use crate::control::guests::{GuestJoin, RelayProcess};
use crate::control::{Control, launch};
use crate::records::log;

impl Control {
    /// Takes guest `id` out of the list: its record says it ended first, then its record goes with
    /// its inbox in one transaction, and watchers learn of each message that went.
    fn end_listed_guest(&self, id: &str) {
        let Some(guest) = self.records.unlist(id) else {
            return;
        };
        guest.mark_ended();
        // Its record and inbox go before anything else can settle: a result its start's prompt
        // owes it is then never written.
        let gone = match blocking_in_place(|| self.records.store().delete_guest(id)) {
            Ok(gone) => gone,
            Err(err) => {
                log("warn", &format!("{err:#}"));
                Vec::new()
            }
        };
        gate_for_test("before-guest-inbox-removal");
        self.bus.drop_inbox(id, gone);
        guest.removed();
        // With its last guest gone, the daemon may become idle.
        self.records.lifecycle().note_change();
    }

    /// Lists again the guests the previous daemon had. Deletes those whose relay ended meanwhile,
    /// with their inboxes.
    pub(crate) fn restore_guests(&self) -> anyhow::Result<()> {
        let restored = self.guests.restore()?;
        for record in restored.ended {
            blocking_in_place(|| self.records.store().delete_guest(&record.agent_id))?;
        }
        let guests = restored.listed.into_iter();
        let guests = guests.map(|info| self.records.guest(self.project_guest(info)));
        self.records.list(guests, None, || ());
        Ok(())
    }

    /// Gives a recovered guest its stable running machine.
    fn project_guest(&self, mut info: ManagedAgent) -> ManagedAgent {
        info.machine_id = self.records.machine_id().to_owned();
        info
    }

    /// Returns the Guest ID for `relay` if it has joined.
    pub(crate) fn guest_of(&self, relay: &RelayProcess) -> Option<String> {
        self.guests.member_of(relay)
    }

    /// Ends the Guest associated with `relay`, if any.
    pub(crate) fn end_relay_guest(&self, relay: &RelayProcess) {
        if let Some(id) = self.guests.end_member(relay) {
            self.end_listed_guest(&id);
        }
    }

    /// Returns the ID of the relay's Guest, creating a Guest only on the first connection (MCP-4).
    /// Returns `Ok(None)` if the relay disconnects before registration or if its Guest has already
    /// ended by the time the daemon handles a call on a new connection.
    pub(crate) async fn join_guest(
        &self,
        join: GuestJoin,
        disconnected: &AtomicBool,
    ) -> Result<Option<String>, ErrorBody> {
        mark_for_test("guest-join-requested");
        let _joining = self.guests.joining().await;
        if let Some(id) = self.guests.rejoin(&join) {
            return Ok(Some(id));
        }
        if join.reconnect {
            return Ok(None);
        }
        let id = self.records.next_id().await?;
        let names = launch::settings_names();
        let remote_names = self.network.running_names();
        let name = self.records.reserve_name(remote_names, names.as_deref());
        let (info, record) = join.info(&id, &name);
        let info = self.project_guest(info);
        if let Err(err) = self.guests.keep_member(&record) {
            self.records.release_name(&name);
            return Err(err);
        }
        let guest = self.records.guest(info);
        self.records.list([guest.clone()], Some(&name), || ());
        gate_for_test("before-guest-registration");
        if !self.guests.register_join(&id, &join, disconnected) {
            self.end_listed_guest(&id);
            return Ok(None);
        }
        gate_for_test("before-guest-announcement");
        guest.publish();
        Ok(Some(id))
    }
}
