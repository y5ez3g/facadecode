//! Stores and delivers messages, including notices from Facade Framework.

// Message numbers, states, outcomes and inboxes.
mod messages;

// Delivery and replies.
mod command_replies;
mod delivery;
mod notices;
mod result_waits;

pub(crate) use delivery::{
    SEND_BEFORE_DEADLINE, SendControl, SendOrder, SendTurn, missing_reply_inbox, pending_message,
};
#[cfg(test)]
pub(crate) use messages::Change;
pub(crate) use messages::{InboxRead, InboxSelection, read_before_deadline, render_start_result};

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use facade_base::api_v1::daemon as wire;
use facade_base::model::agent::AgentRef;
use facade_base::model::error::ErrorBody;
use facade_base::model::message::{
    Delivery, DeliveryFailure, DeliveryStatus, Message, MessageRef, MessagesSnapshot, TextWritten,
};
use tokio::time::Instant;

use crate::bus::command_replies::CommandReplies;
use crate::bus::delivery::TypistWork;
use crate::bus::messages::{DeliveryHandle, Messages, Settled};
use crate::bus::result_waits::ResultWaits;
use crate::network::Network;
use crate::records::api::{self, Cancel};
use crate::records::{Gone, Records};

/// This machine's messages, their deliveries and any outstanding replies and start results.
pub(crate) struct Bus {
    records: Arc<Records>,
    network: Arc<Network>,
    messages: Messages,
    /// The lock held while saving a send route (MSG-4) or reading the store for a send through a
    /// relay.
    send_store: tokio::sync::Mutex<()>,
    command_replies: CommandReplies,
    result_waits: ResultWaits,
}

impl Bus {
    pub(crate) fn new(records: Arc<Records>, network: Arc<Network>) -> Self {
        let table = records.store().message_table();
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
        let mut first_prompts = HashMap::new();
        for kept in self.messages.pending()? {
            let is_prompt = recovered_prompts.contains(&api::number(&kept.message));
            if let Some((id, prompt)) = self.take_up(kept, is_prompt, now, started, &mut typists) {
                first_prompts.insert(id, prompt);
            }
        }
        for agent in self.records.agents() {
            self.watch_creator(&agent, first_prompts.remove(agent.id()));
        }
        for (id, work) in typists {
            let agent = self.records.agent(&id).expect("a running recipient");
            tokio::spawn(self.clone().feed_typist(agent, work));
        }
        Ok(())
    }

    /// Starts a task to deliver start results and local exit notices, including any already queued.
    /// Later calls have no effect.
    pub(crate) fn deliver_results(self: &Arc<Self>) {
        if let Some(results) = self.messages.take_results() {
            tokio::spawn(notices::deliver_results(self.clone(), results));
        }
    }

    /// Reports the settlement of an Inbox send marked at admission for its verified sender.
    fn report_send_failure(self: &Arc<Self>, sent: &Message, settled: Option<Settled>) {
        let (delivery, withdrawn) = match settled {
            Some(Settled::Kept(message)) => (message.delivery, false),
            Some(Settled::Withdrawn(message) | Settled::WithdrawnWhileWaiting { message, .. }) => {
                (message.delivery, true)
            }
            Some(Settled::Cancelled) => return,
            // The inbox was removed after admission, so the submission is unconfirmed.
            None => (
                Delivery {
                    status: DeliveryStatus::Failure,
                    reason: Some(DeliveryFailure::Ended),
                    seen: None,
                    text_written: TextWritten::Unknown,
                    enter_written: None,
                    deadline: None,
                    delivered_via: None,
                    delivered_at: None,
                },
                false,
            ),
        };
        if delivery.status != DeliveryStatus::Failure {
            return;
        }
        let sender = AgentRef {
            machine_id: sent
                .from_machine_id
                .clone()
                .unwrap_or_else(|| self.records.machine_id().to_owned()),
            agent_id: sent.from.clone(),
        };
        self.route_notice(
            sender,
            wire::Notice::SendFailed {
                target: wire::AgentRef {
                    machine_id: self.records.machine_id().to_owned(),
                    agent_id: sent.to.clone(),
                },
                message: wire::MessageRef {
                    machine_id: self.records.machine_id().to_owned(),
                    message_id: sent.message_id.clone(),
                },
                delivery,
                withdrawn,
            },
        );
    }

    /// Reads a page from `owner`'s inbox. `project` selects how many messages from the start of the
    /// page can be marked as delivered. The delivery lock may be held while `project` runs.
    /// `project` must not call any `Bus` method or wait for a lock that other code can hold while
    /// waiting for the delivery lock (ARCH-5).
    pub(crate) async fn read_inbox<T, Room: Send>(
        &self,
        owner: &str,
        is_guest: bool,
        read: InboxRead,
        cancel: Cancel,
        project: impl Fn(&MessagesSnapshot, Option<Room>) -> Result<InboxSelection<T, Room>, ErrorBody>
        + Send,
    ) -> Result<T, ErrorBody> {
        self.messages
            .read_inbox(owner, is_guest, read, cancel, project)
            .await
    }

    /// Message `id` as it stands, where it is kept.
    pub(crate) fn message(&self, id: &str) -> Option<Message> {
        self.messages.message(id)
    }

    /// Whether the store still holds message `number`. Returns `true` if the check fails.
    pub(crate) fn keeps(&self, number: u64) -> bool {
        self.messages.keeps(number)
    }

    /// Reserves a message number for a start result that another machine will send here.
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
