//! Reading inboxes, and messages leaving them.

use std::future::Future;
use std::pin::Pin;
use std::time::SystemTime;

use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::message::{
    DEFAULT_MESSAGES, Delivery, DeliveryFailure, DeliveryStatus, FACADE, MAX_MESSAGES, Message,
    MessageRef, MessagesSnapshot, TextWritten, message_number,
};
use facade_base::task::blocking_in_place;
use facade_base::test_points::pause_for_test;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

use crate::bus::messages::outcome::read_delivery;
#[cfg(test)]
use crate::bus::messages::warn;
use crate::bus::messages::{Deliveries, Due, Messages, OpenMap, Settled};
use crate::records::{CommandRequest, Gone, InboxPage, number_of, time_limits};
use crate::request::Cancel;

/// Selection for an inbox read. Cursors name local inbox messages, replies use stable references.
#[derive(Default)]
pub(crate) struct InboxRead {
    pub(crate) after: Option<String>,
    pub(crate) last: Option<u16>,
    pub(crate) reply_to: Option<MessageRef>,
    pub(crate) wait_until: Option<Instant>,
    /// A snapshot also has a budget for acquiring room for its reply.
    pub(crate) admit_by: Option<Instant>,
}

/// An inbox page may become delivered only once the client has room for its complete answer.
pub(crate) enum InboxSelection<T, Room> {
    Ready {
        count: usize,
        result: T,
        enqueue: Option<Box<dyn FnOnce() + Send>>,
    },
    Wait(Pin<Box<dyn Future<Output = Result<Room, ErrorBody>> + Send>>),
}

impl<T, Room> InboxSelection<T, Room> {
    pub(crate) fn ready(count: usize, result: T) -> Self {
        Self::Ready {
            count,
            result,
            enqueue: None,
        }
    }
}

impl Messages {
    /// Projects whole messages before committing the delivered prefix. A waiting read subscribes
    /// before checking so a post can wake it even if it arrives while the check is in progress.
    pub(in crate::bus) async fn read_inbox<T, Room: Send>(
        &self,
        owner: &str,
        mut read: InboxRead,
        mut cancel: Cancel,
        project: impl Fn(&MessagesSnapshot, Option<Room>) -> Result<InboxSelection<T, Room>, ErrorBody>
        + Send,
    ) -> Result<T, ErrorBody> {
        read.wait_until = read.wait_until.map(Due::inbox_wait);
        if read.after.is_some() && read.last.is_some() {
            return Err(ErrorBody::invalid_argument(
                "Cannot combine after with last; use only one",
            ));
        }
        let after = read.after.as_deref().map(cursor_number).transpose()?;
        let last = read.last.map(last_limit).transpose()?.map(usize::from);
        let reply_to = read
            .reply_to
            .as_ref()
            .map(|reference| {
                let number = stored_number(&reference.message_id)
                    .ok_or_else(|| ErrorBody::invalid_argument("reply_to must name a message"))?;
                Ok::<_, ErrorBody>((reference.machine_id.as_str(), number))
            })
            .transpose()?;
        let mut wait = read.wait_until.map(|until| (until, self.subscribe()));
        let deliveries = &self.deliveries;
        let limit = usize::from(DEFAULT_MESSAGES);
        let mut room = None;

        'read: loop {
            let reservation = {
                let mut open = deliveries.lock();
                if cancel.is_requested() {
                    return Err(read_cancelled());
                }
                if read.admit_by.is_some_and(|until| until <= Instant::now()) {
                    return Err(read_before_deadline());
                }
                if wait
                    .as_ref()
                    .is_some_and(|(until, _)| *until <= Instant::now())
                {
                    break;
                }
                let at = facade_base::time::iso_now();
                let page = InboxPage {
                    machine_id: &deliveries.machine_id,
                    after,
                    last,
                    limit: limit + 1,
                    reply_to,
                    now: &at,
                };
                let mut messages =
                    blocking_in_place(|| deliveries.table.readable_inbox(owner, &page))
                        .map_err(ErrorBody::internal)?;
                if !messages.is_empty() || wait.is_none() {
                    let next_cursor = page_cursor(&mut messages, last.unwrap_or(limit));
                    for message in &mut messages {
                        deliveries.identify(message);
                    }
                    let mut snapshot = MessagesSnapshot {
                        messages,
                        next_cursor,
                    };
                    match project(&snapshot, room.take())? {
                        InboxSelection::Ready {
                            count,
                            result,
                            enqueue,
                        } => {
                            if cancel.is_requested() {
                                return Err(read_cancelled());
                            }
                            if read.admit_by.is_some_and(|until| until <= Instant::now()) {
                                return Err(read_before_deadline());
                            }
                            let prefix = snapshot.messages.get_mut(..count).ok_or_else(|| {
                                ErrorBody::internal(
                                    "inbox projection returned more than its candidate page",
                                )
                            })?;
                            deliveries.deliver_read(&mut open, prefix, &at)?;
                            drop(open);
                            if let Some(enqueue) = enqueue {
                                enqueue();
                            }
                            return Ok(result);
                        }
                        InboxSelection::Wait(reservation) => Some(reservation),
                    }
                } else {
                    None
                }
            };

            if let Some(reservation) = reservation {
                let granted =
                    if let Some(until) = wait.as_ref().map(|(until, _)| *until).or(read.admit_by) {
                        tokio::select! {
                            biased;
                            () = cancel.requested() => return Err(read_cancelled()),
                            () = tokio::time::sleep_until(until) => {
                                if wait.is_some() { break 'read; }
                                return Err(read_before_deadline());
                            }
                            ready = reservation => ready?,
                        }
                    } else {
                        tokio::select! {
                            biased;
                            () = cancel.requested() => return Err(read_cancelled()),
                            ready = reservation => ready?,
                        }
                    };
                room = Some(granted);
                continue;
            }

            drop(room.take());
            let Some((until, changes)) = &mut wait else {
                break;
            };
            loop {
                tokio::select! {
                    biased;
                    () = cancel.requested() => return Err(read_cancelled()),
                    () = tokio::time::sleep_until(*until) => break 'read,
                    change = changes.recv() => match change {
                        Ok(changed) if changed == owner => break,
                        Ok(_) => {},
                        Err(RecvError::Lagged(_)) => break,
                        Err(RecvError::Closed) => break 'read,
                    },
                }
            }
        }
        match project(&MessagesSnapshot::default(), room)? {
            InboxSelection::Ready { result, .. } => Ok(result),
            InboxSelection::Wait(_) => Err(ErrorBody::internal("an empty page waits for room")),
        }
    }

    /// Finds the marked command request in the original recipient's local mailbox.
    pub(in crate::bus) fn command_request(
        &self,
        owner: &str,
        reference: &MessageRef,
    ) -> Result<Option<CommandRequest>, ErrorBody> {
        let deliveries = &self.deliveries;
        if reference.machine_id != deliveries.machine_id {
            return Ok(None);
        }
        let Some(number) = stored_number(&reference.message_id) else {
            return Ok(None);
        };
        blocking_in_place(|| deliveries.table.command_request(owner, number))
            .map_err(ErrorBody::internal)
    }

    /// Looks up the original message in its recipient's inbox.
    pub(in crate::bus) fn reply_in_inbox(
        &self,
        owner: &str,
        reference: &MessageRef,
    ) -> Result<Option<Message>, ErrorBody> {
        if reference.machine_id != self.deliveries.machine_id {
            return Ok(None);
        }
        let Some(number) = message_number(&reference.message_id) else {
            return Ok(None);
        };
        let kept = blocking_in_place(|| self.deliveries.table.inbox_message(owner, number))
            .map_err(ErrorBody::internal)?;
        Ok(kept.map(|kept| kept.message))
    }

    /// Every message in `owner`'s inbox as it stands, oldest first, delivering none.
    #[cfg(test)]
    pub(crate) fn inbox(&self, owner: &str) -> Vec<Message> {
        blocking_in_place(|| self.deliveries.table.inbox(owner)).unwrap_or_else(|err| {
            warn(&format!("{err:#}"));
            Vec::new()
        })
    }

    /// Lets go of the deliveries to `owner`, whose inbox the daemon deleted with it, and tells
    /// watchers that each message `gone` is. Sends waiting on its messages learn they went with it.
    pub(in crate::bus) fn drop_inbox(&self, owner: &str, gone: Vec<Gone>) {
        let mut open = self.deliveries.lock();
        open.retain(|_, delivery| delivery.message.to != owner);
        for message in gone {
            self.deliveries.changed(&message.to);
        }
    }

    /// Deletes the messages older than [`KEPT_FOR`](time_limits::KEPT_FOR) at `now`, telling
    /// watchers each is gone. Returns how many it deleted.
    pub(in crate::bus) fn expire(&self, now: SystemTime) -> anyhow::Result<usize> {
        let before = time_limits::kept_since(now);
        let _open = self.deliveries.lock();
        let gone = blocking_in_place(|| {
            self.deliveries.table.expire_messages(
                &before,
                time_limits::an_hour_ago,
                time_limits::send_route_cutoff,
            )
        })?;
        let count = gone.len();
        for message in gone {
            self.deliveries.changed(&message.to);
        }
        Ok(count)
    }
}

impl Deliveries {
    /// Delivers unread messages, clears any prompt result debts, and tells their sends.
    fn deliver_read(
        &self,
        open: &mut OpenMap,
        messages: &mut [Message],
        at: &str,
    ) -> Result<(), ErrorBody> {
        let mut delivered = Vec::new();
        for message in messages.iter_mut() {
            let delivery = &message.delivery;
            let unsubmitted_notice = message.from == FACADE
                && (delivery.enter_written == Some(false)
                    || (delivery.reason == Some(DeliveryFailure::Timeout)
                        && delivery.text_written == TextWritten::Full));
            if delivery.status == DeliveryStatus::Success
                || (delivery.status == DeliveryStatus::Failure && !unsubmitted_notice)
            {
                continue;
            }
            message.delivery = read_delivery(&message.delivery, at);
            delivered.push(&*message);
        }
        if delivered.is_empty() {
            return Ok(());
        }
        let writes: Vec<(u64, &Delivery)> = delivered
            .iter()
            .map(|message| (number_of(message), &message.delivery))
            .collect();
        let recorded = blocking_in_place(|| self.table.record_unstarted_reads(&writes))
            .map_err(ErrorBody::internal)?;
        pause_for_test("after-read-commit");
        for message in delivered {
            if !recorded.settled.contains(&number_of(message)) {
                continue;
            }
            if let Some(ended) = open.remove(&number_of(message)) {
                ended
                    .settled
                    .send_replace(Some(Settled::Kept(Box::new(message.clone()))));
            }
            self.changed(&message.to);
        }
        Ok(())
    }
}

fn read_cancelled() -> ErrorBody {
    ErrorBody::new(Reason::Cancelled, "The inbox read was cancelled")
}

pub(crate) fn read_before_deadline() -> ErrorBody {
    ErrorBody::new(
        Reason::Unavailable,
        "The inbox read deadline expired before the request was accepted",
    )
}

fn stored_number(id: &str) -> Option<u64> {
    message_number(id).filter(|number| i64::try_from(*number).is_ok())
}

fn cursor_number(cursor: &str) -> Result<u64, ErrorBody> {
    stored_number(cursor).ok_or_else(|| {
        ErrorBody::invalid_argument(format!("{cursor} is not a cursor returned by this inbox"))
    })
}

fn page_cursor(messages: &mut Vec<Message>, limit: usize) -> Option<String> {
    if messages.len() <= limit {
        return None;
    }
    messages.truncate(limit);
    messages.last().map(|last| last.message_id.clone())
}

fn last_limit(last: u16) -> Result<u16, ErrorBody> {
    if (1..=MAX_MESSAGES).contains(&last) {
        Ok(last)
    } else {
        Err(ErrorBody::invalid_argument(format!(
            "last must be between 1 and {MAX_MESSAGES}"
        )))
    }
}
