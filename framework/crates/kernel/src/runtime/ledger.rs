//! What an agent's typist and the keeper of the messages tell each other about a delivery.

use std::time::Duration;

use facade_base::model::message::{DeliveryFailure, TextWritten};
use tokio::time::Instant;

/// The account of the messages being delivered, which their keeper holds. A typist calls it in its
/// agent's turn and holds no lock. A call may write to a store; it waits for no agent and no network.
pub trait Ledger: Send + Sync {
    /// Whether message `number` is still to be typed: open, its paste not begun, and not read. This
    /// allows no paste: only [`Ledger::begin_paste`] does.
    fn still_to_type(&self, number: u64) -> bool;

    /// Records that the paste of message `number` begins, before any of it is written. Its delivery
    /// ends by `deadline`, or later where writing the text takes `needs` (MSG-55).
    fn begin_paste(
        &self,
        number: u64,
        now: Instant,
        deadline: Instant,
        needs: Duration,
    ) -> PasteDecision;

    /// Gives the recorded paste of message `number` back: nothing of it is in the CLI's input, and
    /// the message is still to be typed. Returns false where that could not be recorded: the paste
    /// stays recorded then.
    fn give_back(&self, number: u64) -> bool;

    /// Ends the deliveries among `numbers` still open, as `outcome` says. The typist notes those
    /// that fail, for its actor to log with what the input showed (MSG-54).
    fn settle(&self, numbers: &[u64], outcome: Outcome) -> Settlement;
}

/// What a settlement found and did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settlement {
    /// The deliveries that were open before it.
    pub open_before: Vec<u64>,
    /// Whether to settle them again: they stay open, because the outcome could not be recorded.
    /// False says no more than that this is not needed.
    pub retry: bool,
}

/// Whether a paste may begin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteDecision {
    /// It may, and its delivery ends by `until`.
    Granted { until: Instant },
    /// The message is not to be typed any more.
    Gone,
    /// Its beginning could not be recorded: nothing may be typed now, or a restart could type it
    /// again.
    NotNow,
}

/// How a delivery ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The CLI took the submitted message out of its input.
    Typed,
    /// Not delivered: its recorded paste was never issued, so nothing reached the CLI.
    Unissued { reason: DeliveryFailure },
    /// Not delivered. `text_written` tracks the text that reached the terminal.
    /// `enter_written` tracks the submission key and is None when the write outcome is unknown.
    Failed {
        reason: DeliveryFailure,
        text_written: TextWritten,
        enter_written: Option<bool>,
    },
}

impl Outcome {
    /// Typing began and nobody can say how it ended.
    pub const UNCONFIRMED: Outcome = Outcome::Failed {
        reason: DeliveryFailure::SubmissionUnconfirmed,
        text_written: TextWritten::Unknown,
        enter_written: None,
    };

    /// Not delivered, for `reason`, and none of it typed.
    pub fn untyped(reason: DeliveryFailure) -> Outcome {
        Outcome::Failed {
            reason,
            text_written: TextWritten::None,
            enter_written: Some(false),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    //! A ledger in memory for the tests of the actor and its typist, which answers as a daemon's.

    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    use facade_base::model::message::{DeliveredVia, Delivery, DeliveryStatus, FACADE, Message};
    use tokio::sync::watch;

    use super::*;

    /// How long a delivery may take, and one whose text takes long to write.
    pub(crate) const DELIVERY_LIMIT: Duration = Duration::from_millis(29_500);
    const LONGEST_DELIVERY: Duration = Duration::from_secs(300);
    /// How long after a deadline a send waits for the typist to settle its message.
    pub(crate) const RESPONSE_GRACE: Duration = Duration::from_millis(250);

    /// What a waiting send learns once its message's delivery ends.
    #[derive(Clone, Debug)]
    pub(crate) enum Settled {
        /// Ended, as the store keeps it.
        Kept(Box<Message>),
        /// Failed with none of it typed, and taken out of the inbox.
        Withdrawn(Box<Message>),
    }

    /// A kept message, with the paste it went in once its paste began.
    #[derive(Clone, Debug)]
    pub(crate) struct KeptMessage {
        pub(crate) message: Message,
        pub(crate) paste: Option<u64>,
    }

    /// What outlives a ledger, as a daemon's store outlives the daemon.
    #[derive(Default)]
    pub(crate) struct Store {
        kept: Mutex<BTreeMap<u64, KeptMessage>>,
        last: AtomicU64,
        read_only: AtomicBool,
    }

    impl Store {
        /// Refuses every change until it is told otherwise.
        pub(crate) fn set_read_only(&self, read_only: bool) {
            self.read_only.store(read_only, Ordering::SeqCst);
        }

        fn writable(&self) -> bool {
            !self.read_only.load(Ordering::SeqCst)
        }
    }

    struct Open {
        settled: watch::Sender<Option<Settled>>,
        moved_deadline: Option<Instant>,
    }

    /// The deliveries open over a store.
    struct Deliveries {
        store: Arc<Store>,
        /// Locked before the store.
        open: Mutex<BTreeMap<u64, Open>>,
    }

    impl Ledger for Deliveries {
        fn still_to_type(&self, number: u64) -> bool {
            let open = self.open.lock().unwrap();
            let kept = self.store.kept.lock().unwrap();
            open.contains_key(&number) && kept[&number].paste.is_none()
        }

        fn begin_paste(
            &self,
            number: u64,
            now: Instant,
            deadline: Instant,
            needs: Duration,
        ) -> PasteDecision {
            let mut open = self.open.lock().unwrap();
            let mut kept = self.store.kept.lock().unwrap();
            let Some(delivery) = open.get_mut(&number) else {
                return PasteDecision::Gone;
            };
            let message = kept.get_mut(&number).expect("an open message is kept");
            if message.paste.is_some() {
                return PasteDecision::Gone;
            }
            if !self.store.writable() {
                return PasteDecision::NotNow;
            }
            message.paste = Some(number);
            let until = deadline
                .max(now + needs + DELIVERY_LIMIT)
                .min(now + LONGEST_DELIVERY);
            delivery.moved_deadline = Some(until);
            PasteDecision::Granted { until }
        }

        fn give_back(&self, number: u64) -> bool {
            if !self.store.writable() {
                return false;
            }
            if let Some(message) = self.store.kept.lock().unwrap().get_mut(&number) {
                message.paste = None;
            }
            true
        }

        fn settle(&self, numbers: &[u64], outcome: Outcome) -> Settlement {
            let unissued = matches!(outcome, Outcome::Unissued { .. });
            let mut open = self.open.lock().unwrap();
            let mut kept = self.store.kept.lock().unwrap();
            let still_open = numbers.iter().filter(|number| open.contains_key(number));
            let mut settlement = Settlement {
                open_before: still_open.copied().collect(),
                retry: false,
            };
            for number in numbers {
                let Some(message) = open.get(number).and_then(|_| kept.get_mut(number)) else {
                    continue;
                };
                let pasted = message.paste.is_some();
                if unissued && !pasted {
                    continue;
                }
                let writable = self.store.writable();
                if unissued && !writable {
                    settlement.retry = true;
                    return settlement;
                }
                let ended = Message {
                    delivery: delivery_of(outcome),
                    ..message.message.clone()
                };
                let withdrawn = writable && ended.from != FACADE && withdraws(outcome, pasted);
                if withdrawn {
                    kept.remove(number);
                } else if writable {
                    message.message = ended.clone();
                }
                let settled = if withdrawn {
                    Settled::Withdrawn(Box::new(ended))
                } else {
                    Settled::Kept(Box::new(ended))
                };
                let delivery = open.remove(number).expect("an open delivery");
                delivery.settled.send_replace(Some(settled));
            }
            settlement
        }
    }

    /// The delivery a daemon keeps for `outcome`.
    fn delivery_of(outcome: Outcome) -> Delivery {
        let (reason, text_written, enter_written) = match outcome {
            Outcome::Typed => (None, TextWritten::Full, Some(true)),
            Outcome::Unissued { reason } => (Some(reason), TextWritten::None, Some(false)),
            Outcome::Failed {
                reason,
                text_written,
                enter_written,
            } => (Some(reason), text_written, enter_written),
        };
        let typed = reason.is_none();
        Delivery {
            status: if typed {
                DeliveryStatus::Success
            } else {
                DeliveryStatus::Failure
            },
            reason,
            seen: None,
            text_written,
            enter_written,
            deadline: None,
            delivered_via: typed.then_some(DeliveredVia::TypedIntoInput),
            delivered_at: typed.then(facade_base::time::iso_now),
        }
    }

    /// Whether a daemon takes a message out of its inbox for `outcome`.
    fn withdraws(outcome: Outcome, pasted: bool) -> bool {
        match outcome {
            Outcome::Typed => false,
            Outcome::Unissued { .. } => pasted,
            Outcome::Failed {
                reason,
                text_written,
                ..
            } => {
                let expired = matches!(
                    reason,
                    DeliveryFailure::Timeout
                        | DeliveryFailure::InputDraft
                        | DeliveryFailure::InputInteraction
                        | DeliveryFailure::InputUnknown
                );
                expired && text_written == TextWritten::None && !pasted
            }
        }
    }

    /// Messages as the tests send, read and follow them.
    pub(crate) struct Messages(Arc<Deliveries>);

    impl Messages {
        pub(crate) fn new(store: Arc<Store>) -> Messages {
            Messages(Arc::new(Deliveries {
                store,
                open: Mutex::default(),
            }))
        }

        pub(crate) fn delivery_handle(&self) -> Arc<dyn Ledger> {
            self.0.clone()
        }

        /// Opens the delivery of kept message `number`.
        pub(crate) fn open(&self, number: u64) -> watch::Receiver<Option<Settled>> {
            let (settled, told) = watch::channel(None);
            let delivery = Open {
                settled,
                moved_deadline: None,
            };
            self.0.open.lock().unwrap().insert(number, delivery);
            told
        }

        /// Message `id` as it stands, where it is kept.
        pub(crate) fn message(&self, id: &str) -> Option<Message> {
            let number = id.strip_prefix('m')?.parse().ok()?;
            let kept = self.0.store.kept.lock().unwrap();
            kept.get(&number).map(|kept| kept.message.clone())
        }

        /// The messages whose delivery has not ended.
        pub(crate) fn pending(&self) -> Vec<KeptMessage> {
            let kept = self.0.store.kept.lock().unwrap();
            kept.values()
                .filter(|kept| kept.message.delivery.status == DeliveryStatus::Pending)
                .cloned()
                .collect()
        }

        /// Reads the inbox of `to`. A read takes the messages whose paste has not begun.
        pub(crate) fn read(&self, to: &str) -> Vec<Message> {
            let mut open = self.0.open.lock().unwrap();
            let mut kept = self.0.store.kept.lock().unwrap();
            let inbox = kept.iter_mut().filter(|(_, kept)| kept.message.to == to);
            inbox
                .map(|(number, kept)| {
                    if kept.paste.is_none()
                        && let Some(delivery) = open.remove(number)
                    {
                        kept.message.delivery = Delivery {
                            status: DeliveryStatus::Success,
                            deadline: None,
                            delivered_via: Some(DeliveredVia::ReadByRecipient),
                            delivered_at: Some(facade_base::time::iso_now()),
                            ..kept.message.delivery.clone()
                        };
                        let read = Settled::Kept(Box::new(kept.message.clone()));
                        delivery.settled.send_replace(Some(read));
                    }
                    kept.message.clone()
                })
                .collect()
        }

        /// Settles message `number` where nothing did by two graces after its deadline, or after
        /// the later one its paste was given (MSG-55).
        pub(crate) async fn settle_by_deadline(
            &self,
            number: u64,
            settled: &mut watch::Receiver<Option<Settled>>,
            deadline: Instant,
        ) {
            loop {
                let moved = self.0.open.lock().unwrap().get(&number).map(|open| {
                    let later = open.moved_deadline.filter(|later| *later > deadline);
                    later.unwrap_or(deadline)
                });
                let Some(until) = moved.map(|until| until + RESPONSE_GRACE * 2) else {
                    return;
                };
                if Instant::now() >= until {
                    self.0.settle(&[number], Outcome::UNCONFIRMED);
                    return;
                }
                tokio::select! {
                    _ = settled.wait_for(Option::is_some) => return,
                    () = tokio::time::sleep_until(until) => {}
                }
            }
        }
    }

    /// Messages over an empty store, and that store.
    pub(crate) fn messages() -> (Arc<Messages>, Arc<Store>) {
        let store = Arc::<Store>::default();
        (Arc::new(Messages::new(store.clone())), store)
    }

    /// The number of `message`, which its ID carries.
    pub(crate) fn number(message: &Message) -> u64 {
        message.message_id[1..].parse().expect("a message ID")
    }

    /// Keeps `message` under the next number and opens its delivery.
    pub(crate) fn post_new(
        messages: &Messages,
        message: Message,
    ) -> (Message, watch::Receiver<Option<Settled>>) {
        let store = &messages.0.store;
        let number = store.last.fetch_add(1, Ordering::SeqCst) + 1;
        let message = Message {
            message_id: format!("m{number}"),
            ..message
        };
        let kept = KeptMessage {
            message: message.clone(),
            paste: None,
        };
        store.kept.lock().unwrap().insert(number, kept);
        (message, messages.open(number))
    }

    /// A pending message from #a1 Ada to `to`, which [`post_new`] numbers.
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
}
