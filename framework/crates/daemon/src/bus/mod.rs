//! Stores and delivers messages, including notices from Facade Framework.

// Message numbers, states, outcomes and inboxes.
mod messages;

// Delivery and replies.
mod command_replies;
mod delivery;
mod notices;
mod result_waits;

pub(crate) use delivery::{SendControl, SendOrder, SendTurn, pending_message};
pub(crate) use messages::{InboxRead, InboxSelection, read_before_deadline};
pub(crate) use notices::NoticeArgs;

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use facade_base::model::error::ErrorBody;
use facade_base::model::message::{Message, MessageRef, MessagesSnapshot};
use tokio::time::Instant;

use crate::bus::command_replies::CommandReplies;
use crate::bus::delivery::TypistWork;
use crate::bus::messages::{DeliveryHandle, Messages};
use crate::bus::result_waits::ResultWaits;
use crate::network::Network;
use crate::records::{Gone, Records, number_of};
use crate::request::Cancel;

/// This machine's messages, their deliveries and the replies that Shell commands wait for.
pub(crate) struct Bus {
    records: Arc<Records>,
    network: Arc<Network>,
    messages: Messages,
    /// The lock held while saving a send route (DAPI-28) or reading the store for a send through a
    /// relay.
    send_store: tokio::sync::Mutex<()>,
    command_replies: CommandReplies,
    result_waits: ResultWaits,
}

impl Bus {
    pub(crate) fn new(records: Arc<Records>, network: Arc<Network>) -> Self {
        let table = records.message_table();
        let messages = Messages::new(table, records.machine_id().to_owned());
        Self {
            records,
            network,
            messages,
            send_store: tokio::sync::Mutex::default(),
            command_replies: CommandReplies::default(),
            result_waits: ResultWaits::default(),
        }
    }

    /// The handle an agent's typist delivers messages through.
    pub(crate) fn delivery_handle(&self) -> DeliveryHandle {
        self.messages.delivery_handle()
    }

    /// Takes up messages left pending before clients can issue any new input.
    pub(crate) async fn take_up_messages(
        self: &Arc<Self>,
        recovered_prompts: &HashSet<u64>,
    ) -> anyhow::Result<()> {
        // Deadlines are fixed now: time waiting for room in an input never lengthens a later one.
        let (now, started) = (SystemTime::now(), Instant::now());
        let mut typists: BTreeMap<String, TypistWork> = BTreeMap::new();
        for kept in self.messages.pending()? {
            let is_prompt = recovered_prompts.contains(&number_of(&kept.message));
            self.take_up(kept, is_prompt, now, started, &mut typists);
        }
        for agent in self.records.agents() {
            self.watch_creator(&agent);
        }
        for (id, work) in typists {
            let agent = self.records.agent(&id).expect("a running recipient");
            tokio::spawn(self.clone().feed_typist(agent, work));
        }
        Ok(())
    }

    /// Reads a page from `owner`'s inbox. `project` selects how many messages from the start of the
    /// page can be marked as delivered. The delivery lock may be held while `project` runs.
    /// `project` must not call any `Bus` method or wait for a lock that other code can hold while
    /// waiting for the delivery lock (ARCH-5).
    pub(crate) async fn read_inbox<T, Room: Send>(
        &self,
        owner: &str,
        read: InboxRead,
        cancel: Cancel,
        project: impl Fn(&MessagesSnapshot, Option<Room>) -> Result<InboxSelection<T, Room>, ErrorBody>
        + Send,
    ) -> Result<T, ErrorBody> {
        self.messages.read_inbox(owner, read, cancel, project).await
    }

    /// Message `id` as it stands, where it is kept.
    pub(crate) fn message(&self, id: &str) -> Option<Message> {
        self.messages.message(id)
    }

    /// Reserves the message number under which 0.1.0 and 0.1.1 report a failed start prompt.
    pub(crate) fn reserve_result(&self) -> Result<MessageRef, ErrorBody> {
        self.messages.reserve_result()
    }

    /// Ends pending deliveries to `owner` after the daemon deletes the inbox. `gone` lists the
    /// messages removed with it.
    pub(crate) fn drop_inbox(&self, owner: &str, gone: Vec<Gone>) {
        self.messages.drop_inbox(owner, gone);
    }

    /// Deletes messages more than 30 days old as of `now` and returns the number removed from
    /// inboxes. Withdrawn messages and private receipts do not count.
    pub(crate) fn expire(&self, now: SystemTime) -> anyhow::Result<usize> {
        self.messages.expire(now)
    }

    /// Returns the messages so tests can check how other modules handle them.
    #[cfg(test)]
    pub(crate) fn messages(&self) -> &Messages {
        &self.messages
    }
}
