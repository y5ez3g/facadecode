//! Messages between agents and the person, and what becomes of each.
//!
//! Every message has a number (#mN), given here as the table keeps it, and stays in its recipient's
//! inbox for [`KEPT_FOR`], across daemon restarts. Only the messages still being delivered live in
//! memory, as open deliveries. An open delivery ends once: its recipient's typist types it, a read
//! (a `messages` snapshot, or a guest's prompt or turn-end hook) takes it, its deadline passes,
//! or the person's window delivery is settled.
//!
//! The rules, each kept under the one lock over the open deliveries:
//! - The table hears of a fact before anyone acts on it: a message before it is answered or typed,
//!   a paste before it is written, a read before its snapshot is answered, a settlement before the
//!   send it answers. A restart so finds at most one paste of each agent begun and not settled.
//! - A typist and a read never both take a message: whichever comes first owns it.
//! - A send can cancel before its paste begins. A delivery that times out untyped is withdrawn,
//!   including a start's prompt. The terminal can also withdraw a message once it confirms clearing
//!   its paste before Enter. A withdrawn request keeps a private receipt for repeats.
//! - A start's prompt from an agent reserves that agent a result. Settlement clears the debt in
//!   the same transaction and writes a result if delivery failed.
//! - A send with a request ID finds, within the hour, the message it kept first, and keeps no other.
//!   A confirmed command reply keeps a private receipt for its sender's retries.
//! - A message to the person counts as delivered once a window subscription takes it. The table
//!   keeps the window outcomes before answering, and each window's snapshot uses those receipts.

mod handle;
mod human;
mod inbox;
mod outcome;
mod restart;
mod settle;

use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, SystemTime};

use facade_base::model::error::ErrorBody;
use facade_base::{
    model::agent::AgentRef,
    model::message::{AgentDeliverStartResultArgs, MessageRef},
};
use facade_base::{
    model::agent::ManagedAgent,
    model::message::{
        DeliveredVia, Delivery, DeliveryFailure, DeliveryStatus, Message, SendOutcome, TextWritten,
    },
};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::Instant;

use crate::store::{Kept, KeptMessage, MessageTable, RequestId, SendRouteBinding};
use crate::{Cancel, HUMAN, REQUEST_HOUR, blocking_in_place};

pub(crate) use handle::DeliveryHandle;
pub(crate) use human::human_result;
pub(crate) use inbox::{InboxRead, InboxSelection, read_before_deadline};
pub(crate) use outcome::{Due, Outcome};
pub(crate) use restart::{Recipient, TakeUp, decide};

/// How long messages are kept (MSG-9, STORE-12).
pub(crate) const KEPT_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// How long past a deadline the typist has to say how the delivery ended, and as long again where
/// its paste had begun.
pub(crate) const RESPONSE_GRACE: Duration = Duration::from_millis(250);

/// A send's whole time: its delivery and the typist's grace to answer on both sides of it.
pub(crate) const SEND_TIME: Duration =
    crate::DELIVERY_TIME.saturating_add(RESPONSE_GRACE.saturating_mul(2));

/// How many changes a slow `messages` watcher may fall behind by before it misses some.
const CHANGES_QUEUED: usize = 1024;

/// What a waiting send learns once its message's delivery ends. A message whose inbox went closes
/// the channel with nothing.
#[derive(Clone, Debug)]
pub(crate) enum Settled {
    /// Ended, as the table keeps it.
    Kept(Box<Message>),
    /// Failed with none of it typed, and taken out of the inbox: its sender may send it again.
    Withdrawn(Box<Message>),
    /// Timed out after overlapping the recipient's wait for a specific reply.
    WithdrawnWhileWaiting {
        message: Box<Message>,
        expected_reply_to: MessageRef,
    },
    /// Withdrawn by its send's `cancel` before its paste began; not kept.
    Cancelled,
}

/// A change for `messages` watchers: a message kept or changed, or one gone.
#[derive(Clone, Debug)]
pub(crate) enum Change {
    Updated(Box<Message>),
    Removed { to: String },
}

impl Change {
    /// Whose inbox it is in.
    pub(crate) fn to(&self) -> &str {
        match self {
            Change::Updated(message) => &message.to,
            Change::Removed { to } => to,
        }
    }
}

/// What a post kept: a new message being delivered, or the one its request ID kept before.
pub(crate) enum Posted {
    New(Message, watch::Receiver<Option<Settled>>),
    Earlier(Earlier),
}

/// The message a request ID kept before: still being delivered, or ended as it stands.
pub(crate) enum Earlier {
    Delivering(Message, watch::Receiver<Option<Settled>>),
    Settled(Message),
    /// The message's private receipt. A failure with no reason records an explicit cancellation.
    Withdrawn(Message),
    HumanReady(SendOutcome),
}

/// The result a start's prompt owes the agent or guest that sent it.
pub(crate) struct OwedResult {
    /// The number reserved on the creator's machine.
    reference: MessageRef,
    /// The started agent as it stands; the result describes it as it is when the prompt ends.
    agent: Box<dyn Fn() -> (ManagedAgent, u64) + Send + Sync>,
    prompt: PromptWatch,
    incident: Option<(ManagedAgent, u64)>,
}

impl OwedResult {
    pub(crate) fn new(
        reference: MessageRef,
        prompt: PromptWatch,
        agent: impl Fn() -> (ManagedAgent, u64) + Send + Sync + 'static,
    ) -> Self {
        Self {
            reference,
            prompt,
            agent: Box::new(agent),
            incident: None,
        }
    }
}

/// The first prompt's committed failure, identified by the actor incident it describes.
#[derive(Clone)]
pub(crate) struct PromptWatch {
    number: u64,
    failed_incident: Arc<AtomicU64>,
}

impl PromptWatch {
    pub(crate) fn new(number: u64) -> Self {
        Self {
            number,
            failed_incident: Arc::new(AtomicU64::new(0)),
        }
    }
}

pub(crate) enum PromptNotice {
    Report,
    Owned,
    InFlight(watch::Receiver<Option<Settled>>),
}

/// A result ready for the daemon to deliver before its deadline.
pub(crate) enum PostedResult {
    Local {
        message: Message,
        deadline: Instant,
        settled: watch::Receiver<Option<Settled>>,
    },
    Remote {
        args: AgentDeliverStartResultArgs,
        deadline: Instant,
    },
}

/// The number of message `message`, which the table numbered.
pub(crate) fn number(message: &Message) -> u64 {
    parse_number(&message.message_id).expect("a numbered message")
}

/// The number in a message ID, written `m4` or `#m4`.
fn parse_number(id: &str) -> Option<u64> {
    let digits = id.strip_prefix('#').unwrap_or(id).strip_prefix('m')?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn warn(message: &str) {
    facade_base::log::write("daemon", "warn", message);
}

/// MSG-54: how the daemon's warning for a failed message begins, as
/// `#a1 m4 to #a2 failed (timeout)`.
pub(crate) fn failure_warning(
    from: &str,
    number: u64,
    to: &str,
    reason: DeliveryFailure,
) -> String {
    let reason = serde_json::to_value(reason)
        .ok()
        .and_then(|word| word.as_str().map(str::to_owned))
        .unwrap_or_default();
    format!("#{from} m{number} to #{to} failed ({reason})")
}

/// A message being delivered.
struct Open {
    message: Message,
    /// Whether its paste began: the compatibility read can still take it.
    pasted: bool,
    /// The later deadline set at paste start for the estimated transfer (MSG-55).
    moved_deadline: Option<Instant>,
    /// Whether it is a start's prompt, which has no send call to cancel.
    prompt: bool,
    /// The result it owes, where it is a start's prompt from an agent or guest.
    owes: Option<OwedResult>,
    /// The first reply filter that overlapped this delivery.
    expected_reply_to: Option<MessageRef>,
    /// Told what became of it. Dropped untold where its inbox went first.
    settled: watch::Sender<Option<Settled>>,
}

impl Open {
    /// Whether the send itself can cancel this delivery.
    fn may_cancel(&self) -> bool {
        !self.pasted && !self.prompt && self.owes.is_none()
    }

    fn note_reply_wait(&mut self, wait: &GuestReplyWait, machine_id: &str, at: &str) {
        let sender_machine = self
            .message
            .from_machine_id
            .as_deref()
            .unwrap_or(machine_id);
        if self.expected_reply_to.is_none()
            && self.may_cancel()
            && self.message.reply_to.is_none()
            && self
                .message
                .delivery
                .deadline
                .as_deref()
                .is_some_and(|due| due > at)
            && sender_machine == wait.reference.machine_id
        {
            self.expected_reply_to = Some(wait.reference.clone());
        }
    }
}

/// A Guest's filtered read after it found its inbox empty of matching messages.
struct GuestReplyWait {
    reference: MessageRef,
    until: Instant,
    cancel: Cancel,
}

impl GuestReplyWait {
    fn active(&self) -> bool {
        self.until > Instant::now() && !self.cancel.is_requested()
    }
}

/// The open deliveries and the table under them, shared by [`Messages`] and its typists' handles.
struct Deliveries {
    machine_id: String,
    table: MessageTable,
    /// By number. Taken before any write to the table, so that a read, the beginning of a paste and
    /// a settlement never interleave.
    open: Mutex<OpenDeliveries>,
    changes: broadcast::Sender<Change>,
    results: mpsc::UnboundedSender<PostedResult>,
}

type OpenMap = HashMap<u64, Open>;

#[derive(Default)]
struct OpenDeliveries {
    agents: OpenMap,
    guest_reply_waits: HashMap<String, Weak<GuestReplyWait>>,
}

impl Deliveries {
    fn lock(&self) -> MutexGuard<'_, OpenDeliveries> {
        self.open.lock().unwrap()
    }

    fn reference(&self, message_id: String) -> MessageRef {
        MessageRef {
            machine_id: self.machine_id.clone(),
            message_id,
        }
    }

    /// Supplies the full reference for a window notification, a cross-machine send, or a command reply.
    fn identify(&self, message: &mut Message) {
        if message.to == HUMAN
            || message.delivery.delivered_via == Some(DeliveredVia::ReturnedToRequest)
            || message
                .from_machine_id
                .as_ref()
                .is_some_and(|from| from != &self.machine_id)
        {
            message.message_ref = Some(self.reference(message.message_id.clone()));
        }
    }

    fn updated(&self, message: &Message) {
        let _ = self
            .changes
            .send(Change::Updated(Box::new(message.clone())));
    }

    fn removed(&self, to: String) {
        let _ = self.changes.send(Change::Removed { to });
    }

    /// Opens the delivery of `message`. Returns the receiver its settlement reaches.
    fn open(
        open: &mut OpenMap,
        message: Message,
        pasted: bool,
        prompt: bool,
        owes: Option<OwedResult>,
    ) -> watch::Receiver<Option<Settled>> {
        let (settled, receiver) = watch::channel(None);
        let delivery = Open {
            message,
            pasted,
            moved_deadline: None,
            prompt,
            owes,
            expected_reply_to: None,
            settled,
        };
        open.insert(number(&delivery.message), delivery);
        receiver
    }

    /// Writes `message` under the next number, unless its sender kept one with `request_id` within
    /// the hour.
    fn keep(
        &self,
        message: &Message,
        request_id: Option<&str>,
        caller_window_id: Option<&str>,
        notify_failure: bool,
        binding: Option<&SendRouteBinding>,
    ) -> Result<Kept, ErrorBody> {
        let since = hour_ago();
        let request = request_id.map(|id| RequestId {
            id,
            since: &since,
            caller_window_id,
        });
        blocking_in_place(|| {
            self.table
                .insert_message(message, request, notify_failure, binding)
        })
        .map_err(ErrorBody::internal)
    }

    fn posted(&self, open: &mut OpenDeliveries, kept: Kept) -> Posted {
        match kept {
            Kept::New(mut message) => {
                self.identify(&mut message);
                let settled = Self::open(&mut open.agents, message.clone(), false, false, None);
                if let Some(wait) = open
                    .guest_reply_waits
                    .get(&message.to)
                    .and_then(Weak::upgrade)
                    && wait.active()
                {
                    open.agents
                        .get_mut(&number(&message))
                        .expect("the message's delivery was just opened")
                        .note_reply_wait(&wait, &self.machine_id, &facade_base::time::iso_now());
                }
                self.updated(&message);
                Posted::New(message, settled)
            }
            Kept::Earlier(kept) => Posted::Earlier(self.earlier(open, kept)),
        }
    }

    /// A request ID's kept message, with a way to wait while its delivery is open.
    fn earlier(&self, open: &OpenDeliveries, kept: KeptMessage) -> Earlier {
        let KeptMessage {
            mut message,
            window_delivery,
            withdrawn,
            ..
        } = kept;
        self.identify(&mut message);
        if withdrawn {
            return Earlier::Withdrawn(message);
        }
        if message.to == HUMAN {
            return Earlier::HumanReady(SendOutcome {
                message,
                repeated: true,
                withdrawn: false,
                window_delivery,
            });
        }
        match open.agents.get(&number(&message)) {
            Some(delivery) => {
                Earlier::Delivering(delivery.message.clone(), delivery.settled.subscribe())
            }
            None => Earlier::Settled(message),
        }
    }
}

/// An hour before now, as the table writes times: a request ID finds messages kept since.
fn hour_ago() -> String {
    let now = SystemTime::now();
    facade_base::time::iso_time(
        now.checked_sub(REQUEST_HOUR)
            .unwrap_or(SystemTime::UNIX_EPOCH),
    )
}

/// The daemon's messages.
pub(crate) struct Messages {
    deliveries: Arc<Deliveries>,
    /// The results written, until the daemon takes them.
    results: Mutex<Option<mpsc::UnboundedReceiver<PostedResult>>>,
}

impl Messages {
    pub(crate) fn new(table: MessageTable, machine_id: String) -> Messages {
        let (results, receiver) = mpsc::unbounded_channel();
        Messages {
            deliveries: Arc::new(Deliveries {
                machine_id,
                table,
                open: Mutex::default(),
                changes: broadcast::channel(CHANGES_QUEUED).0,
                results,
            }),
            results: Mutex::new(Some(receiver)),
        }
    }

    /// The handle an agent's typist delivers through.
    pub(crate) fn delivery_handle(&self) -> DeliveryHandle {
        DeliveryHandle::of(self.deliveries.clone())
    }

    /// Every result written from now on, once each, for the daemon to deliver. Only the first call
    /// gets them.
    pub(crate) fn take_results(&self) -> Option<mpsc::UnboundedReceiver<PostedResult>> {
        self.results.lock().unwrap().take()
    }

    /// Follows new messages, delivery changes and messages gone.
    pub(crate) fn subscribe(&self) -> broadcast::Receiver<Change> {
        self.deliveries.changes.subscribe()
    }

    /// Keeps a new pending message and opens its delivery. Where its sender kept one with
    /// `request_id` within the hour, keeps nothing and returns that one instead.
    pub(crate) fn post(
        &self,
        message: Message,
        request_id: Option<&str>,
        caller_window_id: Option<&str>,
        notify_failure: bool,
    ) -> Result<Posted, ErrorBody> {
        self.post_with_route(message, request_id, caller_window_id, notify_failure, None)
    }

    pub(crate) fn post_with_route(
        &self,
        message: Message,
        request_id: Option<&str>,
        caller_window_id: Option<&str>,
        notify_failure: bool,
        binding: Option<&SendRouteBinding>,
    ) -> Result<Posted, ErrorBody> {
        let mut open = self.deliveries.lock();
        let kept = self.deliveries.keep(
            &message,
            request_id,
            caller_window_id,
            notify_failure,
            binding,
        )?;
        Ok(self.deliveries.posted(&mut open, kept))
    }

    /// The message this caller kept for `to` with `request_id` within the hour, if any.
    pub(crate) fn find_request(
        &self,
        from_machine_id: &str,
        from: &str,
        to: &str,
        request_id: &str,
        caller_window_id: Option<&str>,
    ) -> Result<Option<Earlier>, ErrorBody> {
        let open = self.deliveries.lock();
        let since = hour_ago();
        let request = RequestId {
            id: request_id,
            since: &since,
            caller_window_id,
        };
        let found = blocking_in_place(|| {
            self.deliveries
                .table
                .find_request(from_machine_id, from, to, request)
        })
        .map_err(ErrorBody::internal)?;
        Ok(found.map(|kept| self.deliveries.earlier(&open, kept)))
    }

    /// Keeps the confirmed command reply as a private receipt under its reserved number.
    pub(crate) fn keep_command_reply(
        &self,
        message: &Message,
        request_id: Option<&str>,
    ) -> Result<Message, ErrorBody> {
        let _open = self.deliveries.lock();
        let since = hour_ago();
        let request = request_id.map(|id| RequestId {
            id,
            since: &since,
            caller_window_id: None,
        });
        let mut kept =
            blocking_in_place(|| self.deliveries.table.keep_command_reply(message, request))
                .map_err(ErrorBody::internal)?;
        self.deliveries.identify(&mut kept);
        Ok(kept)
    }

    /// Commits a local number for a start result or command reply before handoff.
    pub(crate) fn reserve_result(&self) -> Result<MessageRef, ErrorBody> {
        let _open = self.deliveries.lock();
        let number = blocking_in_place(|| self.deliveries.table.reserve_result_number())
            .map_err(ErrorBody::internal)?;
        Ok(self.deliveries.reference(format!("m{number}")))
    }

    /// Keeps a result under its reserved number and opens its delivery on this machine.
    pub(crate) fn accept_reserved_result(
        &self,
        recipient: &AgentRef,
        message: &Message,
    ) -> Result<Option<Posted>, ErrorBody> {
        if message.to != recipient.agent_id {
            return Err(ErrorBody::invalid_argument(
                "The start result names a different recipient",
            ));
        }
        let mut open = self.deliveries.lock();
        let kept = blocking_in_place(|| {
            self.deliveries
                .table
                .insert_reserved_result(recipient, message)
        })
        .map_err(ErrorBody::internal)?;
        Ok(kept.map(|kept| self.deliveries.posted(&mut open, kept)))
    }

    /// Withdraws message `number` for its send's `cancel` before its paste begins. After the store
    /// hides it and keeps any replay receipt, the send learns it was cancelled and watchers that
    /// it is gone.
    pub(crate) fn withdraw(&self, number: u64) -> bool {
        let deliveries = &self.deliveries;
        let mut open = deliveries.lock();
        if !open.agents.get(&number).is_some_and(Open::may_cancel) {
            return false;
        }
        let cancelled = Delivery {
            status: DeliveryStatus::Failure,
            reason: None,
            seen: None,
            text_written: TextWritten::None,
            enter_written: Some(false),
            deadline: None,
            delivered_via: None,
            delivered_at: None,
        };
        match blocking_in_place(|| {
            deliveries
                .table
                .settle_with_withdrawals(&[(number, &cancelled)], &[], &[number])
        }) {
            Ok(written) if written.settled.contains(&number) => {}
            Ok(_) => return false,
            Err(err) => {
                warn(&format!("{err:#}; #m{number} goes on"));
                return false;
            }
        }
        let Some(gone) = open.agents.remove(&number) else {
            return false;
        };
        gone.settled.send_replace(Some(Settled::Cancelled));
        deliveries.removed(gone.message.to);
        true
    }

    /// Opens the delivery of a start's prompt, kept with its agent's record and pending with no
    /// deadline until its delivery begins. `owes` is the result it owes its sender.
    pub(crate) fn deliver_prompt(
        &self,
        prompt: Message,
        owes: Option<OwedResult>,
    ) -> watch::Receiver<Option<Settled>> {
        let mut open = self.deliveries.lock();
        self.deliveries.updated(&prompt);
        Deliveries::open(&mut open.agents, prompt, false, true, owes)
    }

    /// Begins the delivery of prompt `number` once its agent's tools connected or never will: gives
    /// it `deadline`, and `from_name` where it had no sender's name. Returns the prompt as it now
    /// stands, or None where it is no longer open. A deadline the table could not write is only
    /// logged: after a restart the prompt gets a whole delivery's time.
    pub(crate) fn begin_prompt(
        &self,
        number: u64,
        deadline: &str,
        from_name: Option<String>,
    ) -> Option<Message> {
        let mut open = self.deliveries.lock();
        let prompt = &mut open.agents.get_mut(&number)?.message;
        let table = &self.deliveries.table;
        if let Err(err) =
            blocking_in_place(|| table.begin_prompt(number, deadline, from_name.as_deref()))
        {
            warn(&format!("{err:#}"));
        }
        prompt.delivery.deadline = Some(deadline.to_string());
        if prompt.from_name.is_none() {
            prompt.from_name = from_name;
        }
        self.deliveries.updated(prompt);
        Some(prompt.clone())
    }

    /// Message `id` as it stands, where it is kept.
    pub(crate) fn message(&self, id: &str) -> Option<Message> {
        let number = parse_number(id)?;
        let mut message = blocking_in_place(|| self.deliveries.table.message(number))
            .unwrap_or_else(|err| {
                warn(&format!("{err:#}"));
                None
            })?;
        self.deliveries.identify(&mut message);
        Some(message)
    }

    /// Whether message `number` is kept. A table that cannot say counts as yes, so nothing is
    /// deleted on a guess.
    pub(crate) fn keeps(&self, number: u64) -> bool {
        blocking_in_place(|| self.deliveries.table.keeps_message(number)).unwrap_or(true)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use facade_base::model::error::Reason;
    use facade_base::{
        model::agent::ManagedAgent,
        model::message::{
            DeliveredVia, Delivery, DeliveryFailure, DeliverySeen, DeliveryStatus,
            MAX_MESSAGES_LIMIT, Message, MessagesSnapshot, MessagesWatchArgs, TextWritten,
        },
    };
    use tokio::sync::watch;
    use tokio::time::Instant;

    use super::*;
    use crate::store::{AgentRecord, Store};
    use crate::{DELIVERY_TIME, delivery_ceiling, delivery_limit};
    use facade_base::test_support::TestFolder;

    /// Posts `message` with no request ID, as a new message: its numbered self and the receiver its
    /// settlement reaches.
    pub(crate) fn post_new(
        messages: &Messages,
        message: Message,
    ) -> (Message, watch::Receiver<Option<Settled>>) {
        match messages.post(message, None, None, false).unwrap() {
            Posted::New(message, settled) => (message, settled),
            Posted::Earlier(_) => unreachable!("a message with no request ID is new"),
        }
    }

    /// Messages over a store in memory, and that store.
    pub(crate) fn messages() -> (Arc<Messages>, Arc<Store>) {
        let store = Store::in_memory();
        let messages = Messages::new(store.message_table(), store.test_machine_id());
        (Arc::new(messages), store)
    }

    /// A store with its actual machine identity for tests of message references and request keys.
    fn messages_on_disk(folder: &TestFolder) -> (Messages, Arc<Store>) {
        let opened = Store::open(folder, &[]).unwrap();
        let messages = Messages::new(opened.store.message_table(), opened.machine_id);
        (messages, opened.store)
    }

    /// A pending message from #a1 Ada to `to`, which the store numbers as it keeps it.
    pub(crate) fn message(number: u64, to: &str) -> Message {
        Message {
            message_ref: None,
            from_machine_id: None,
            reply_to_machine_id: None,
            message_id: format!("m{number}"),
            from: "a1".into(),
            from_name: Some("Ada".into()),
            to: to.into(),
            text: format!("message {number}"),
            reply_to: None,
            command_line_reply: false,
            from_window: None,
            call_id: None,
            result: None,
            at: "2026-11-10T00:00:00.000Z".into(),
            delivery: Delivery {
                status: DeliveryStatus::Pending,
                reason: None,
                seen: None,
                text_written: TextWritten::None,
                enter_written: Some(false),
                deadline: Some("2026-11-10T00:00:29.500Z".into()),
                delivered_via: None,
                delivered_at: None,
            },
        }
    }

    /// The message as `settled` says it was settled and kept.
    fn kept(settled: &watch::Receiver<Option<Settled>>) -> Message {
        match settled.borrow().clone() {
            Some(Settled::Kept(message)) => *message,
            other => panic!("not settled as kept: {other:?}"),
        }
    }

    /// The message a failure withdrew, as its send was told.
    fn withdrawn(settled: &watch::Receiver<Option<Settled>>) -> Message {
        match settled.borrow().clone() {
            Some(Settled::Withdrawn(message)) => *message,
            other => panic!("not withdrawn: {other:?}"),
        }
    }

    /// Posts message `number`, which must be the next number the store gives.
    fn post(messages: &Messages, number: u64, to: &str) -> watch::Receiver<Option<Settled>> {
        let (posted, settled) = post_new(messages, message(number, to));
        assert_eq!(
            posted.message_id,
            format!("m{number}"),
            "the store numbers messages in order"
        );
        settled
    }

    fn ids(snapshot: &MessagesSnapshot) -> Vec<&str> {
        snapshot
            .messages
            .iter()
            .map(|message| message.message_id.as_str())
            .collect()
    }

    /// A message with a request ID is posted once for the caller and recipient. It can be found
    /// while its delivery is open and once it settles.
    #[test]
    fn a_request_id_posts_one_message_found_while_delivered_and_once_settled() {
        let folder = TestFolder::new("messages-request");
        let (post, _store) = messages_on_disk(&folder);
        let machine_id = &post.deliveries.machine_id;
        let now = facade_base::time::iso_now();
        let fresh = |to: &str| Message {
            at: now.clone(),
            from: HUMAN.into(),
            ..message(0, to)
        };
        let Posted::New(first, _) = post
            .post(fresh("a2"), Some("r1"), Some("win-1"), false)
            .unwrap()
        else {
            panic!("a new message")
        };
        let again = post
            .post(fresh("a2"), Some("r1"), Some("win-2"), false)
            .unwrap();
        assert!(
            matches!(&again, Posted::Earlier(Earlier::Delivering(message, _)) if *message == first),
            "it joins the first even from another window"
        );
        assert!(matches!(
            post.find_request(machine_id, HUMAN, "a2", "r1", Some("win-1"))
                .unwrap(),
            Some(Earlier::Delivering(..))
        ));
        post.settle(&[1], Outcome::Typed);
        let settled = post
            .find_request(machine_id, HUMAN, "a2", "r1", None)
            .unwrap();
        assert!(matches!(
            settled,
            Some(Earlier::Settled(message)) if message.delivery.status == DeliveryStatus::Success
        ));
        for (machine, from, to, request, window) in [
            (machine_id.as_str(), HUMAN, "a2", "r2", Some("win-1")),
            (machine_id.as_str(), "a4", "a2", "r1", None),
            ("another-machine", HUMAN, "a2", "r1", Some("win-1")),
            (machine_id.as_str(), HUMAN, "a3", "r1", Some("win-1")),
        ] {
            assert!(
                post.find_request(machine, from, to, request, window)
                    .unwrap()
                    .is_none()
            );
        }
        let different = post
            .post(fresh("a3"), Some("r1"), Some("win-1"), false)
            .unwrap();
        assert!(matches!(different, Posted::New(message, _) if message.message_id == "m2"));
    }

    /// MSG-4, MSG-54: a send repeated with its request ID gets the result its first send got, with
    /// what Facade Framework saw of the input, also from a daemon that opens the store again.
    #[test]
    fn a_repeated_request_gets_the_same_result_and_what_facade_saw() {
        let folder = TestFolder::new("messages-request-seen");
        let (post, store) = messages_on_disk(&folder);
        let machine_id = post.deliveries.machine_id.clone();
        let fresh = || Message {
            at: facade_base::time::iso_now(),
            from: HUMAN.into(),
            ..message(0, "a2")
        };
        let Posted::New(..) = post
            .post(fresh(), Some("r1"), Some("win-1"), false)
            .unwrap()
        else {
            panic!("a new message")
        };
        post.settle(
            &[1],
            Outcome::Failed {
                reason: DeliveryFailure::SubmissionUnconfirmed,
                text_written: TextWritten::Full,
                enter_written: Some(true),
                seen: Some(DeliverySeen::LineBreak),
            },
        );
        let Some(Earlier::Settled(first)) = post
            .find_request(&machine_id, HUMAN, "a2", "r1", None)
            .unwrap()
        else {
            panic!("settled")
        };
        assert_eq!(first.delivery.seen, Some(DeliverySeen::LineBreak));
        let again = |post: &Messages| match post
            .post(fresh(), Some("r1"), Some("win-1"), false)
            .unwrap()
        {
            Posted::Earlier(Earlier::Settled(message)) => message,
            _ => panic!("not the first send's result"),
        };
        assert_eq!(again(&post), first);
        // The messages table keeps it, so a daemon that opens the store again answers the same.
        drop((post, store));
        let (reopened, _store) = messages_on_disk(&folder);
        assert_eq!(again(&reopened), first);
    }

    /// A cancellation takes a message out of the inbox and keeps its receipt for a repeated send.
    /// A send cannot cancel a begun paste. Its typist withdraws it where it never wrote the paste.
    #[test]
    fn a_cancelled_message_and_a_paste_never_written_are_withdrawn_and_not_kept() {
        let folder = TestFolder::new("messages-cancelled");
        let (post, _store) = messages_on_disk(&folder);
        let typist = post.delivery_handle();
        let message = Message {
            at: facade_base::time::iso_now(),
            ..message(1, "a2")
        };
        let Posted::New(sent, settled) = post
            .post(message.clone(), Some("cancelled"), None, false)
            .unwrap()
        else {
            panic!("a new message")
        };
        let mut changes = post.subscribe();
        assert!(post.withdraw(1));
        assert!(matches!(*settled.borrow(), Some(Settled::Cancelled)));
        assert!(matches!(
            changes.try_recv(),
            Ok(Change::Removed { to }) if to == "a2"
        ));
        assert!(
            post.message("m1").is_none() && !post.withdraw(1),
            "not kept, and withdrawn once"
        );
        assert_eq!(
            typist.begin_paste(&[1]),
            Some(Vec::new()),
            "its paste never begins"
        );
        let (reopened, _store) = messages_on_disk(&folder);
        let repeated = reopened
            .post(message, Some("cancelled"), None, false)
            .unwrap();
        assert!(
            matches!(repeated, Posted::Earlier(Earlier::Withdrawn(receipt))
        if receipt.message_id == sent.message_id
            && receipt.delivery.status == DeliveryStatus::Failure
            && receipt.delivery.reason.is_none()
            && receipt.text.is_empty())
        );
        let pasting = self::post(&post, 2, "a2");
        assert_eq!(typist.begin_paste(&[2]), Some(vec![2]));
        assert!(!post.withdraw(2), "a message whose paste began goes on");
        let _typed = self::post(&post, 3, "a2");
        post.settle(&[3], Outcome::Typed);
        assert!(!post.withdraw(3), "a settled message stays");
        assert!(post.message("m2").is_some() && post.message("m3").is_some());

        typist.settle(
            &[2],
            Outcome::Withdrawn {
                reason: DeliveryFailure::Timeout,
                text_written: TextWritten::None,
                enter_written: Some(false),
                seen: None,
            },
        );
        let receipt = withdrawn(&pasting).delivery;
        assert_eq!(
            (
                receipt.status,
                receipt.reason,
                receipt.text_written,
                receipt.enter_written
            ),
            (
                DeliveryStatus::Failure,
                Some(DeliveryFailure::Timeout),
                TextWritten::None,
                Some(false)
            )
        );
        assert!(post.message("m2").is_none());
    }

    /// A delivery's deadline is what is left of its send's 30 seconds as it reached the daemon, at
    /// most 29.5 seconds (MSG-1, MSG-18 to MSG-21, MSG-23, MCP-11): no unit test lengthens them.
    #[tokio::test(start_paused = true)]
    async fn a_delivery_s_deadline_is_what_is_left_of_its_send_at_most_29_5_seconds() {
        let left = |time_left_ms| Due::within(time_left_ms).instant - Instant::now();
        assert_eq!(left(Some(1_200)), Duration::from_millis(1_200));
        assert_eq!(left(Some(60_000)), Duration::from_millis(29_500));
        assert_eq!(left(None), Duration::from_millis(29_500));
        assert_eq!(DELIVERY_TIME, Duration::from_millis(29_500));
    }

    /// The default read returns what was not delivered, delivers it, and never returns it again;
    /// `all` pages everything; `ids` rereads by ID within the inbox only.
    #[test]
    fn reading_delivers_what_it_returns_and_only_from_the_reader_s_inbox() {
        let (post, _store) = messages();
        let typist = post.delivery_handle();
        let mut settled = Vec::new();
        for number in 1..=5 {
            settled.push(self::post(
                &post,
                number,
                if number == 4 { "a3" } else { "a2" },
            ));
        }
        post.settle(&[2], Outcome::Typed);
        // A failure that is no timeout's keeps its message: a timeout withdraws it.
        post.settle(&[3], Outcome::untyped(DeliveryFailure::Unsupported));
        let delivered_at = |id| post.message(id).unwrap().delivery.delivered_at;
        assert!(
            delivered_at("m2").is_some() && delivered_at("m3").is_none(),
            "a failed message was not delivered"
        );
        let first = post
            .read(
                "a2",
                &MessagesWatchArgs {
                    limit: Some(1),
                    ..MessagesWatchArgs::default()
                },
            )
            .unwrap();
        assert_eq!(
            (ids(&first), first.next_cursor.as_deref()),
            (vec!["m1"], Some("m1")),
            "what was not delivered, a page at a time"
        );
        assert_eq!(
            typist.begin_paste(&[1]),
            Some(Vec::new()),
            "a message read before its paste is never typed"
        );
        let next = post
            .read(
                "a2",
                &MessagesWatchArgs {
                    cursor: first.next_cursor.clone(),
                    ..MessagesWatchArgs::default()
                },
            )
            .unwrap();
        assert_eq!(
            (ids(&next), next.next_cursor.clone()),
            (vec!["m3", "m5"], None),
            "a failed message is not delivered yet"
        );
        assert!(
            next.messages.iter().all(
                |message| message.delivery.delivered_via == Some(DeliveredVia::ReadByRecipient)
            )
        );
        assert_eq!(
            kept(&settled[4]).delivery.delivered_via,
            Some(DeliveredVia::ReadByRecipient),
            "the sender learns the message was read"
        );
        assert!(
            ids(&post.read("a2", &MessagesWatchArgs::default()).unwrap()).is_empty(),
            "nothing is returned twice"
        );
        let all = post
            .read(
                "a2",
                &MessagesWatchArgs {
                    all: true,
                    ..MessagesWatchArgs::default()
                },
            )
            .unwrap();
        assert_eq!(ids(&all), ["m1", "m2", "m3", "m5"]);
        assert_eq!(
            all.messages[1].delivery.delivered_via,
            Some(DeliveredVia::TypedIntoInput),
            "delivered messages keep how"
        );
        let by_id = post
            .read(
                "a2",
                &MessagesWatchArgs {
                    ids: Some(vec!["#m2".into(), "m4".into(), "m9".into()]),
                    ..MessagesWatchArgs::default()
                },
            )
            .unwrap();
        assert_eq!(
            (ids(&by_id), by_id.not_found.clone()),
            (vec!["m2"], vec!["m4".to_string(), "m9".into()]),
            "another inbox's message is not found"
        );
        let none = post
            .read(
                "a2",
                &MessagesWatchArgs {
                    ids: Some(vec!["m4".into()]),
                    ..MessagesWatchArgs::default()
                },
            )
            .unwrap_err();
        assert_eq!(none.data.reason, Reason::NotFound);
        post.settle(&[5], Outcome::Typed);
        assert_eq!(
            post.message("m5").unwrap().delivery.delivered_via,
            Some(DeliveredVia::ReadByRecipient),
            "the first settlement stays"
        );
        let inbox: Vec<String> = post
            .inbox("a2")
            .into_iter()
            .map(|message| message.message_id)
            .collect();
        assert_eq!(
            inbox,
            ["m1", "m2", "m3", "m5"],
            "the whole inbox, delivering nothing"
        );
    }

    /// A message whose paste began is delivered by a read too, and its typist finishes it: what
    /// reached the terminal is not known. A failed message keeps what was written.
    #[test]
    fn a_read_during_typing_delivers_the_message_with_its_effects_unknown() {
        let (post, _store) = messages();
        let typist = post.delivery_handle();
        let settled = self::post(&post, 1, "a2");
        self::post(&post, 2, "a2");
        assert_eq!(typist.begin_paste(&[1, 2]), Some(vec![1, 2]));
        typist.settle(
            &[2],
            Outcome::Failed {
                reason: DeliveryFailure::SubmissionUnconfirmed,
                text_written: TextWritten::Full,
                enter_written: Some(true),
                seen: None,
            },
        );
        let read = post.read("a2", &MessagesWatchArgs::default()).unwrap();
        let delivery = |at: usize| &read.messages[at].delivery;
        assert_eq!(
            (
                delivery(0).status,
                delivery(0).text_written,
                delivery(0).enter_written
            ),
            (DeliveryStatus::Success, TextWritten::Unknown, None)
        );
        assert!(settled.borrow().is_some(), "its sender learns it was read");
        assert_eq!(
            (delivery(1).text_written, delivery(1).enter_written),
            (TextWritten::Full, Some(true))
        );
        typist.settle(&[1], Outcome::Typed);
        assert_eq!(
            post.message("m1").unwrap().delivery.delivered_via,
            Some(DeliveredVia::ReadByRecipient)
        );
    }

    #[test]
    fn a_read_takes_ids_or_a_page_and_a_limit_from_1_to_200() {
        let (post, _store) = messages();
        let refused = |args: MessagesWatchArgs| post.read("a2", &args).unwrap_err().message;
        assert!(
            refused(MessagesWatchArgs {
                ids: Some(vec!["m1".into()]),
                all: true,
                ..MessagesWatchArgs::default()
            })
            .starts_with("ids selects messages itself")
        );
        assert!(
            refused(MessagesWatchArgs {
                ids: Some(Vec::new()),
                ..MessagesWatchArgs::default()
            })
            .starts_with("ids takes 1 to 100")
        );
        assert_eq!(
            refused(MessagesWatchArgs {
                limit: Some(201),
                ..MessagesWatchArgs::default()
            }),
            "limit must be between 1 and 200"
        );
        assert_eq!(
            refused(MessagesWatchArgs {
                cursor: Some("next".into()),
                ..MessagesWatchArgs::default()
            }),
            "next is not a cursor returned by this inbox"
        );
        assert!(
            refused(MessagesWatchArgs {
                last: Some(1),
                limit: Some(5),
                ..MessagesWatchArgs::default()
            })
            .starts_with("last selects messages itself")
        );
        assert_eq!(
            refused(MessagesWatchArgs {
                last: Some(0),
                ..MessagesWatchArgs::default()
            }),
            "last must be between 1 and 200"
        );
    }

    /// A read and a paste never both take a message. Only the projected prefix is delivered.
    #[tokio::test]
    async fn a_typist_and_a_read_never_both_take_a_message() {
        let (post, _store) = messages();
        let typist = post.delivery_handle();
        let post_for_read = |number| {
            let mut message = message(number, "a2");
            message.delivery.deadline = Some(Due::now().at);
            post_new(&post, message).1
        };
        let typing = post_for_read(1);
        let read = post_for_read(2);
        let later = post_for_read(3);
        assert_eq!(typist.begin_paste(&[1]), Some(vec![1]));
        assert!(
            !typist.still_to_type(1),
            "once its paste began, it is not to be typed again"
        );
        let first = post
            .read_inbox(
                "a2",
                false,
                InboxRead::default(),
                crate::Cancel::default(),
                |page, _: Option<()>| {
                    assert_eq!(ids(page), ["m2", "m3"]);
                    Ok(super::InboxSelection::ready(1, page.messages[0].clone()))
                },
            )
            .await
            .unwrap();
        assert_eq!(first.message_id, "m2");
        assert!(typing.borrow().is_none());
        assert_eq!(
            kept(&read).delivery.delivered_via,
            Some(DeliveredVia::ReadByRecipient)
        );
        assert!(!typist.still_to_type(2), "once read, it is never typed");
        assert_eq!(typist.begin_paste(&[2]), Some(Vec::new()));
        assert!(later.borrow().is_none());
        let continued = post
            .read_inbox(
                "a2",
                false,
                InboxRead {
                    after: Some(first.message_id),
                    ..InboxRead::default()
                },
                crate::Cancel::default(),
                |page, _: Option<()>| {
                    Ok(super::InboxSelection::ready(
                        page.messages.len(),
                        page.clone(),
                    ))
                },
            )
            .await
            .unwrap();
        assert_eq!(ids(&continued), ["m3"]);
        assert_eq!(
            kept(&later).delivery.delivered_via,
            Some(DeliveredVia::ReadByRecipient)
        );
    }

    /// Each change is in the store when the call that makes it returns: the message, the beginning
    /// of its paste, its settlement, and the read that delivers it.
    #[test]
    fn every_change_is_in_the_store_when_its_call_returns() {
        let (post, store) = messages();
        let typist = post.delivery_handle();
        for number in 1..=3 {
            self::post(&post, number, "a2");
        }
        let table = store.message_table();
        let kept = |number| table.message(number).unwrap().unwrap();
        assert_eq!(kept(1).delivery.status, DeliveryStatus::Pending);
        assert_eq!(typist.begin_paste(&[2, 1]), Some(vec![2, 1]));
        let pasted: Vec<(String, Option<u64>)> = post
            .pending()
            .unwrap()
            .into_iter()
            .map(|kept| (kept.message.message_id, kept.paste))
            .collect();
        assert_eq!(
            pasted,
            [
                ("m1".into(), Some(2)),
                ("m2".into(), Some(2)),
                ("m3".into(), None)
            ],
            "the paste is named by its first message"
        );
        typist.settle(&[1, 2], Outcome::Typed);
        assert_eq!(
            (
                kept(1).delivery.delivered_via,
                kept(2).delivery.delivered_via
            ),
            (
                Some(DeliveredVia::TypedIntoInput),
                Some(DeliveredVia::TypedIntoInput)
            )
        );
        post.read("a2", &MessagesWatchArgs::default()).unwrap();
        assert_eq!(
            kept(3).delivery.delivered_via,
            Some(DeliveredVia::ReadByRecipient)
        );
    }

    /// A paste whose beginning cannot be recorded is not typed; its messages stay to be typed, and
    /// the next try may record it.
    #[test]
    fn nothing_is_typed_where_a_paste_s_beginning_cannot_be_recorded() {
        let (post, store) = messages();
        let typist = post.delivery_handle();
        self::post(&post, 1, "a2");
        store.set_read_only(true);
        assert_eq!(typist.begin_paste(&[1]), None);
        assert!(typist.still_to_type(1), "it waits to be typed");
        store.set_read_only(false);
        assert_eq!(typist.begin_paste(&[1]), Some(vec![1]));
    }

    /// Dropping an inbox the daemon deleted tells a send waiting on one of its messages that it
    /// went, and watchers that each is removed; what its owner sent stays.
    #[test]
    fn a_removed_inbox_takes_its_messages_and_tells_their_sends() {
        let (post, store) = messages();
        let waiting = self::post(&post, 1, "a2");
        self::post(&post, 2, "a3");
        let mut changes = post.subscribe();
        post.drop_inbox("a2", store.delete("a2", crate::an_hour_ago).unwrap());
        assert!(post.message("m1").is_none() && post.message("m2").is_some());
        assert!(matches!(
            changes.try_recv(),
            Ok(Change::Removed { to }) if to == "a2"
        ));
        assert!(
            changes.try_recv().is_err(),
            "only the removed inbox's message"
        );
        assert!(
            waiting.has_changed().is_err(),
            "the send learns that the message went with its inbox"
        );
        assert!(waiting.borrow().is_none());
        post.settle(&[1], Outcome::Typed);
        assert!(
            post.message("m1").is_none(),
            "a late settlement brings nothing back"
        );
    }

    /// Messages are kept 30 days from when they were sent; watchers are told each deleted one is
    /// removed, and the numbers of deleted ones are never given again.
    #[test]
    fn messages_older_than_30_days_are_deleted_and_numbers_go_on() {
        let (post, _store) = messages();
        let now = facade_base::time::parse_iso_time("2026-12-10T00:00:00.001Z").unwrap();
        self::post(&post, 1, "a2");
        post_new(
            &post,
            Message {
                at: "2026-11-10T00:00:00.002Z".into(),
                ..message(2, "a2")
            },
        );
        let mut changes = post.subscribe();
        assert_eq!(
            post.expire(now).unwrap(),
            1,
            "only the one sent more than 30 days before"
        );
        assert!(matches!(
            changes.try_recv(),
            Ok(Change::Removed { to }) if to == "a2"
        ));
        assert!(
            changes.try_recv().is_err(),
            "watchers are told of the expired one alone"
        );
        assert!(!post.keeps(1) && post.keeps(2));
        assert_eq!(post_new(&post, message(3, "a2")).0.message_id, "m3");
    }

    /// A message neither its typist nor a read settled by its deadline and a grace is settled here:
    /// as `timeout` where its paste had not begun, which withdraws it.
    #[tokio::test(start_paused = true)]
    async fn a_message_nobody_settled_by_its_deadline_fails_as_timeout() {
        let (post, _store) = messages();
        let message = Message {
            at: facade_base::time::iso_now(),
            ..message(1, "a2")
        };
        let Posted::New(sent, mut settled) = post
            .post(message.clone(), Some("timeout"), None, false)
            .unwrap()
        else {
            panic!("a new message")
        };
        let deadline = Instant::now() + Duration::from_secs(1);
        post.settle_by_deadline(1, &mut settled, deadline).await;
        assert_eq!(Instant::now(), deadline + RESPONSE_GRACE);
        let delivery = withdrawn(&settled).delivery;
        assert_eq!(
            (delivery.status, delivery.reason, delivery.text_written),
            (
                DeliveryStatus::Failure,
                Some(DeliveryFailure::Timeout),
                TextWritten::None
            )
        );
        assert!(post.inbox("a2").is_empty());
        let repeated = post.post(message, Some("timeout"), None, false).unwrap();
        assert!(
            matches!(repeated, Posted::Earlier(Earlier::Withdrawn(receipt))
        if receipt.message_id == sent.message_id && receipt.delivery == delivery)
        );
    }

    /// A typist that never settles a message it began typing holds its send no longer than the
    /// deadline and two graces: the message fails as unconfirmed, with what reached the terminal
    /// unknown.
    #[tokio::test(start_paused = true)]
    async fn a_send_whose_typist_never_answers_settles_after_the_deadline_and_two_graces() {
        let (post, _store) = messages();
        let mut settled = self::post(&post, 1, "a2");
        assert_eq!(
            post.delivery_handle().begin_paste(&[1]),
            Some(vec![1]),
            "its typist began typing it"
        );
        let deadline = Instant::now() + Duration::from_millis(50);
        tokio::time::timeout(
            Duration::from_secs(5),
            post.settle_by_deadline(1, &mut settled, deadline),
        )
        .await
        .expect("the send is answered");
        let waited = Instant::now() - deadline;
        assert!(
            waited >= RESPONSE_GRACE * 2 && waited < RESPONSE_GRACE * 3,
            "answered {waited:?} after the deadline"
        );
        let delivery = post.message("m1").unwrap().delivery;
        assert_eq!(
            (
                delivery.status,
                delivery.reason,
                delivery.text_written,
                delivery.enter_written
            ),
            (
                DeliveryStatus::Failure,
                Some(DeliveryFailure::SubmissionUnconfirmed),
                TextWritten::Unknown,
                None
            )
        );
    }

    /// MSG-55. Honor a later paste deadline even when it arrives during the last grace period.
    /// An earlier deadline cannot shorten the wait. Report an unconfirmed submission two grace
    /// periods after the final deadline.
    #[tokio::test(start_paused = true)]
    async fn msg_55_a_send_waits_for_the_deadline_its_typist_moved() {
        let (post, _store) = messages();
        let mut settled = self::post(&post, 1, "a2");
        let handle = post.delivery_handle();
        assert_eq!(handle.begin_paste(&[1]), Some(vec![1]));
        let deadline = Instant::now() + Duration::from_millis(50);
        let moved = deadline + Duration::from_secs(10);
        let last = moved + Duration::from_secs(10);
        handle.move_deadline(&[1], moved);
        handle.move_deadline(&[1], deadline);
        let mover = async {
            tokio::time::sleep_until(moved + RESPONSE_GRACE + RESPONSE_GRACE / 2).await;
            handle.move_deadline(&[1], last);
        };
        tokio::time::timeout(Duration::from_secs(60), async {
            tokio::join!(post.settle_by_deadline(1, &mut settled, deadline), mover)
        })
        .await
        .expect("the send is answered");
        let waited = Instant::now() - last;
        assert!(
            waited >= RESPONSE_GRACE * 2 && waited < RESPONSE_GRACE * 3,
            "answered {waited:?} after the last moved deadline"
        );
        let delivery = post.message("m1").unwrap().delivery;
        assert_eq!(
            (delivery.status, delivery.reason),
            (
                DeliveryStatus::Failure,
                Some(DeliveryFailure::SubmissionUnconfirmed)
            )
        );
    }

    /// A send whose recipient's inbox goes before its message is settled returns at once, with
    /// nothing settled.
    #[tokio::test(start_paused = true)]
    async fn a_send_whose_inbox_went_returns_at_once() {
        let (post, store) = messages();
        let mut settled = self::post(&post, 1, "a2");
        let started = Instant::now();
        post.drop_inbox("a2", store.delete("a2", crate::an_hour_ago).unwrap());
        post.settle_by_deadline(1, &mut settled, started + Duration::from_secs(29))
            .await;
        assert_eq!(Instant::now(), started);
        assert!(settled.borrow().is_none());
    }

    /// Agent `id`'s record, as a result gives it.
    fn agent(id: &str) -> ManagedAgent {
        serde_json::from_value(serde_json::json!({
            "agent_id": id, "name": "Nova", "cli": "claude", "cwd": "/w",
            "machine_id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
            "windows": [{
                "machine_id": "3f2504e0-4f89-41d3-9a0c-0305e82c3301", "window_id": "terminal"
            }],
            "location_id": "loc-1", "pid": 7, "process": "running",
            "cols": 80, "rows": 24, "created_at": "2026-11-11T00:00:00.000Z", "root": "a1",
            "yolo": true, "state": "idle", "tools_state": "available",
        }))
        .unwrap()
    }

    /// Agent `id`'s stored record.
    fn record(id: &str) -> AgentRecord {
        AgentRecord {
            agent_id: id.into(),
            name: "Pixel".into(),
            cli: "claude".into(),
            cwd: "/w".into(),
            pid: 7,
            created_at: "2026-11-11T00:00:00.000Z".into(),
            exit: None,
            creator_stop: false,
            run_birth: None,
            rule: None,
            session: None,
            windows: vec![facade_base::model::machine::WindowRef {
                machine_id: "test-machine".into(),
                window_id: "terminal".into(),
            }],
            location_source_window: None,
            creator: None,
            creator_machine_id: None,
            start_machine_id: "test-machine".into(),
            start_window_id: None,
            root: id.into(),
            root_machine_id: "test-machine".into(),
            yolo: false,
            request_id: None,
            prompt: None,
            location_id: facade_base::model::machine::location_id("/w"),
        }
    }

    /// A start's prompt from `caller` to `to`, kept with `to`'s record and delivered, which owes
    /// `caller` a result for call 7. Returns the prompt's number and the result's.
    fn prompt(post: &Messages, store: &Store, caller: &str, to: &str) -> (u64, u64) {
        let prompt = Message {
            from: caller.into(),
            call_id: Some("7".into()),
            delivery: Delivery {
                deadline: None,
                ..message(0, to).delivery
            },
            ..message(0, to)
        };
        let (kept, owed) = store
            .insert_with_prompt(&record(to), &prompt, true, None)
            .unwrap();
        let owed = owed.expect("a prompt from an agent owes it a result");
        let number_owed = parse_number(&owed.message_id).unwrap();
        let mut info = agent(to);
        info.machine_id.clone_from(&owed.machine_id);
        drop(post.deliver_prompt(
            kept.clone(),
            Some(OwedResult::new(
                owed,
                PromptWatch::new(number(&kept)),
                move || (info.clone(), 0),
            )),
        ));
        (number(&kept), number_owed)
    }

    /// A typed or read prompt uses no result number. A prompt failure settles and writes the
    /// Facade Framework result in the same transaction, under the reserved number, with its call and facts.
    #[test]
    fn a_prompt_s_settlement_writes_the_result_it_owes_and_hands_it_on_once() {
        let folder = TestFolder::new("messages-prompt-result");
        let (post, store) = messages_on_disk(&folder);
        let mut results = post.take_results().unwrap();
        assert!(post.take_results().is_none(), "the results go to one taker");
        for caller in ["a1", "a3", "a5"] {
            store.insert(&record(caller)).unwrap();
        }
        let (typed, owed) = prompt(&post, &store, "a1", "a2");
        let begun = post
            .begin_prompt(typed, "2026-11-11T00:00:29.500Z", None)
            .unwrap();
        assert_eq!(
            begun.delivery.deadline.as_deref(),
            Some("2026-11-11T00:00:29.500Z")
        );
        post.settle(&[typed], Outcome::Typed);
        assert_eq!(
            post.message(&format!("m{typed}"))
                .unwrap()
                .delivery
                .delivered_via,
            Some(DeliveredVia::TypedIntoInput)
        );
        assert_eq!(post.message(&format!("m{owed}")), None);
        assert!(results.try_recv().is_err());

        let (read, owed) = prompt(&post, &store, "a3", "a4");
        assert_eq!(
            ids(&post.read("a4", &MessagesWatchArgs::default()).unwrap()),
            [format!("m{read}")]
        );
        assert_eq!(post.message(&format!("m{owed}")), None);
        assert!(results.try_recv().is_err());

        let (failed, owed) = prompt(&post, &store, "a5", "a6");
        post.settle(&[failed], Outcome::untyped(DeliveryFailure::Timeout));
        let PostedResult::Local {
            message: result, ..
        } = results.try_recv().unwrap()
        else {
            panic!("the failure result is for a local caller")
        };
        assert_eq!(result.message_id, format!("m{owed}"));
        assert_eq!(result, post.message(&format!("m{owed}")).unwrap());
        assert_eq!(
            (
                result.from.as_str(),
                result.to.as_str(),
                result.call_id.as_deref()
            ),
            ("facade", "a5", Some("7"))
        );
        assert_eq!(result.delivery.status, DeliveryStatus::Pending);
        assert!(post.delivery_handle().still_to_type(owed));
        assert_eq!(
            result.result.unwrap().prompt.delivery.reason,
            Some(DeliveryFailure::Timeout)
        );
        assert!(post.message(&format!("m{failed}")).is_none());
        assert!(
            post.read("a6", &MessagesWatchArgs::default())
                .unwrap()
                .messages
                .is_empty()
        );
        assert!(results.try_recv().is_err(), "with no second result");

        let (orphaned, owed) = prompt(&post, &store, "a7", "a8");
        post.settle(&[orphaned], Outcome::untyped(DeliveryFailure::Timeout));
        assert!(
            results.try_recv().is_err(),
            "no result for a caller that is not listed"
        );
        assert_eq!(post.message(&format!("m{owed}")), None);
    }

    /// A prompt read before its delivery begins is no longer delivered: beginning it gives nothing
    /// to type.
    #[test]
    fn a_prompt_read_before_its_delivery_begins_is_not_typed() {
        let folder = TestFolder::new("messages-prompt-read");
        let (post, store) = messages_on_disk(&folder);
        store.insert(&record("a1")).unwrap();
        let (number, _) = prompt(&post, &store, "a1", "a2");
        post.read("a2", &MessagesWatchArgs::default()).unwrap();
        assert_eq!(
            post.begin_prompt(number, "2026-11-11T00:00:29.500Z", None),
            None
        );
        assert_eq!(
            post.message(&format!("m{number}"))
                .unwrap()
                .delivery
                .deadline,
            None
        );
    }

    /// A take, as a guest's prompt and turn-end hooks make, hands over every message not yet
    /// delivered, page after page, oldest first, and delivers them: the next take finds none.
    #[test]
    fn a_take_hands_over_every_page_of_what_was_not_delivered() {
        let (post, _store) = messages();
        let count = u64::from(MAX_MESSAGES_LIMIT) * 2 + 1;
        for number in 1..=count {
            self::post(&post, number, "a2");
        }
        self::post(&post, count + 1, "a3");
        let taken: Vec<String> = post
            .take("a2")
            .unwrap()
            .into_iter()
            .map(|message| message.message_id)
            .collect();
        assert_eq!(
            taken,
            (1..=count)
                .map(|number| format!("m{number}"))
                .collect::<Vec<_>>(),
            "three pages, in order"
        );
        assert!(post.take("a2").unwrap().is_empty(), "taking delivered them");
        assert_eq!(
            post.message("m1").unwrap().delivery.delivered_via,
            Some(DeliveredVia::ReadByRecipient)
        );
    }

    /// A pending message whose deadline is `deadline`.
    fn pending(deadline: &str) -> Message {
        let mut message = message(5, "a2");
        message.delivery.deadline = Some(deadline.into());
        message
    }

    /// A pending message keeps what is left of its deadline, up to the delivery ceiling; where
    /// its recipient is decides the rest. MSG-41 leaves a begun paste alone, even before its
    /// deadline.
    #[test]
    fn a_pending_message_is_taken_up_by_what_is_left_of_its_deadline_and_where_its_recipient_is() {
        let now = facade_base::time::parse_iso_time("2026-11-11T12:00:00.000Z").unwrap();
        let ten = Duration::from_secs(10);
        let soon = pending("2026-11-11T12:00:10.000Z");
        assert_eq!(
            decide(&soon, None, Recipient::Running, now),
            TakeUp::Type(ten)
        );
        assert_eq!(
            decide(&soon, Some(4), Recipient::Running, now),
            TakeUp::Settle(Outcome::UNCONFIRMED)
        );
        assert_eq!(
            decide(&soon, None, Recipient::NotListed, now),
            TakeUp::Wait(ten)
        );
        assert_eq!(
            decide(&soon, Some(4), Recipient::NotListed, now),
            TakeUp::Wait(ten)
        );
        assert_eq!(
            decide(&soon, None, Recipient::Ended, now),
            TakeUp::Settle(Outcome::untyped(DeliveryFailure::Ended))
        );
        let ended_pasted = Outcome::Failed {
            reason: DeliveryFailure::Ended,
            text_written: TextWritten::Unknown,
            enter_written: None,
            seen: None,
        };
        assert_eq!(
            decide(&soon, Some(4), Recipient::Ended, now),
            TakeUp::Settle(ended_pasted)
        );
        let past = pending("2026-11-11T11:59:59.999Z");
        assert_eq!(
            decide(&past, None, Recipient::Running, now),
            TakeUp::Settle(Outcome::untyped(DeliveryFailure::Timeout))
        );
        assert_eq!(
            decide(&past, Some(4), Recipient::Running, now),
            TakeUp::Settle(Outcome::UNCONFIRMED)
        );
        assert_eq!(
            decide(&past, None, Recipient::NotListed, now),
            TakeUp::Settle(Outcome::untyped(DeliveryFailure::Timeout))
        );
        let at_deadline = pending("2026-11-11T12:00:00.000Z");
        assert_eq!(
            decide(&at_deadline, None, Recipient::Running, now),
            TakeUp::Settle(Outcome::untyped(DeliveryFailure::Timeout))
        );
        // A deadline far ahead, as a clock set back since leaves it, is capped at the delivery
        // ceiling.
        assert_eq!(
            decide(
                &pending("2026-11-11T13:00:00.000Z"),
                None,
                Recipient::Running,
                now
            ),
            TakeUp::Type(delivery_ceiling())
        );
        // A deadline that cannot be read has passed.
        assert_eq!(
            decide(&pending("soon"), None, Recipient::Running, now),
            TakeUp::Settle(Outcome::untyped(DeliveryFailure::Timeout))
        );
        // A start's prompt kept while its CLI's tools connected has no deadline yet: its whole
        // delivery time begins now.
        let held = Message {
            delivery: Delivery {
                deadline: None,
                ..pending("soon").delivery
            },
            ..pending("soon")
        };
        assert_eq!(
            decide(&held, None, Recipient::Running, now),
            TakeUp::Type(delivery_limit())
        );
        assert_eq!(
            decide(&held, None, Recipient::NotListed, now),
            TakeUp::Wait(delivery_limit())
        );
        assert_eq!(
            decide(&held, None, Recipient::Ended, now),
            TakeUp::Settle(Outcome::untyped(DeliveryFailure::Ended))
        );
    }
}
