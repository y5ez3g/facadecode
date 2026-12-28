//! Helpers for testing the runtime with terminals supplied by the test and no keeper process.

use std::path::Path;
use std::sync::Arc;

use facade_base::api_v1::Size;
use facade_base::install::HeldPrograms;
use facade_base::model::error::ErrorBody;
use facade_base::process::ProcessExit;
use facade_base::sockets::ServerSocket;
use facade_base::terminal::PtyMaster;
use tokio::io::BufReader;
use tokio::sync::{mpsc, oneshot};

use super::agent::{self, AgentCommand, FIRST_RUN};
use super::events::Reporter;
use super::runs::{self, PreparedRun};
use super::{
    Agent, Connected, NewRun, RunId, RunOf, Runtime, StartSlot, Started, StartedFacts, exit_sink,
};

/// The size of the terminals.
const SIZE: Size = Size { cols: 80, rows: 24 };

/// Creates a `Connected` value for `home` without looking for a keeper.
pub fn unconnected(home: &Path, programs: Arc<HeldPrograms>) -> Connected {
    Connected::new(home, programs)
}

/// Connects the runtime to a simulated keeper and returns the keeper's end of the connection.
pub async fn connect_keeper(runtime: &Runtime) -> BufReader<ServerSocket> {
    runtime.0.runs.connect_test_keeper().await
}

/// Sets up the first run of agent `id` on terminal `master` using the CLI rule named by `rule`.
/// `tools` indicates whether the CLI received Facade Framework's tools.
pub fn start_on(
    runtime: &Runtime,
    id: &str,
    rule: &str,
    tools: bool,
    master: PtyMaster,
) -> Started {
    let (commands, mailbox) = mpsc::channel(agent::MAX_QUEUED_COMMANDS);
    let of = RunOf::New { commands, mailbox };
    started_on(
        runtime,
        id,
        FIRST_RUN,
        Some(rule.to_owned()),
        tools,
        master,
        of,
    )
}

/// Waits for the previous run to drain, then sets up the resumed run on `master`.
pub async fn resume_on(
    agent: &Agent,
    tools: bool,
    master: PtyMaster,
) -> Result<Started, ErrorBody> {
    let _drained = agent.wait_drained().await?;
    let number = agent.next_run(SIZE).await?;
    let of = RunOf::Resumed(agent.clone());
    Ok(started_on(
        &agent.runtime,
        agent.id(),
        number,
        None,
        tools,
        master,
        of,
    ))
}

/// Simulates the keeper reporting that agent `id` exited with `exit`.
pub fn report_exit(runtime: &Runtime, id: &str, exit: ProcessExit) {
    runtime.0.runs.record_exit(id, exit);
}

/// Simulates the loss of the agent's actor while its CLI keeps running.
pub async fn lose_actor(agent: &Agent) {
    let (reply, gone) = oneshot::channel();
    agent.handle.send(AgentCommand::Remove { reply }).await;
    let _ = gone.await;
}

/// START-46. Returns whether the agent retains the last relay's tool status until the run ends.
pub fn holds_tools_to_the_end(agent: &Agent) -> bool {
    agent.handle.holds_tools_to_the_end()
}

fn started_on(
    runtime: &Runtime,
    id: &str,
    number: u64,
    rule: Option<String>,
    tools: bool,
    master: PtyMaster,
    of: RunOf,
) -> Started {
    let (reporter, events) = Reporter::new(RunId(number));
    let commands = match &of {
        RunOf::New { commands, .. } => commands.clone(),
        RunOf::Resumed(agent) => agent.handle.mailbox(),
    };
    let (sink, exit) = exit_sink(commands);
    let started = runtime.0.runs.start_on(id, number, master, sink);
    let tools = if tools {
        runs::ToolsGiven::Injected
    } else {
        runs::ToolsGiven::NotInjected
    };
    Started {
        runtime: runtime.clone(),
        id: id.to_owned(),
        facts: StartedFacts {
            process: started.process,
            credential_digest: None,
            launch_command: None,
        },
        run: Some(NewRun {
            number,
            of,
            rule,
            session: None,
            size: SIZE,
            colors: None,
            slot: StartSlot::new(()),
            allow_auto_answer: false,
            master: started.master,
            prepared: PreparedRun::of_test(tools),
            reporter,
            events,
            exit,
        }),
    }
}

#[cfg(test)]
pub(super) mod ledger {
    //! A ledger in memory for the tests of the actor and its typist, which answers as a daemon's.

    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use facade_base::model::message::{
        DeliveredVia, Delivery, DeliveryFailure, DeliveryStatus, FACADE, Message, TextWritten,
    };
    use tokio::sync::watch;
    use tokio::time::Instant;

    use crate::runtime::ledger::{Ledger, Outcome, PasteDecision, Settlement};

    /// How long a delivery may take, and one whose text takes long to write.
    pub(in crate::runtime) const DELIVERY_LIMIT: Duration = Duration::from_millis(29_500);
    const LONGEST_DELIVERY: Duration = Duration::from_secs(300);
    /// How long after a deadline a send waits for the typist to settle its message.
    pub(in crate::runtime) const RESPONSE_GRACE: Duration = Duration::from_millis(250);

    /// What a waiting send learns once its message's delivery ends.
    #[derive(Clone, Debug)]
    pub(in crate::runtime) enum Settled {
        /// Ended, as the store keeps it.
        Kept(Box<Message>),
        /// Failed with none of it typed, and taken out of the inbox.
        Withdrawn(Box<Message>),
    }

    /// A kept message, with the paste it went in once its paste began.
    #[derive(Clone, Debug)]
    pub(in crate::runtime) struct KeptMessage {
        pub(in crate::runtime) message: Message,
        pub(in crate::runtime) paste: Option<u64>,
    }

    /// What outlives a ledger, as a daemon's store outlives the daemon.
    #[derive(Default)]
    pub(in crate::runtime) struct Store {
        kept: Mutex<BTreeMap<u64, KeptMessage>>,
        last: AtomicU64,
        read_only: AtomicBool,
    }

    impl Store {
        /// Refuses every change until it is told otherwise.
        pub(in crate::runtime) fn set_read_only(&self, read_only: bool) {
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
    pub(in crate::runtime) struct Messages(Arc<Deliveries>);

    impl Messages {
        pub(in crate::runtime) fn new(store: Arc<Store>) -> Messages {
            Messages(Arc::new(Deliveries {
                store,
                open: Mutex::default(),
            }))
        }

        pub(in crate::runtime) fn delivery_handle(&self) -> Arc<dyn Ledger> {
            self.0.clone()
        }

        /// Opens the delivery of kept message `number`.
        pub(in crate::runtime) fn open(&self, number: u64) -> watch::Receiver<Option<Settled>> {
            let (settled, told) = watch::channel(None);
            let delivery = Open {
                settled,
                moved_deadline: None,
            };
            self.0.open.lock().unwrap().insert(number, delivery);
            told
        }

        /// Message `id` as it stands, where it is kept.
        pub(in crate::runtime) fn message(&self, id: &str) -> Option<Message> {
            let number = id.strip_prefix('m')?.parse().ok()?;
            let kept = self.0.store.kept.lock().unwrap();
            kept.get(&number).map(|kept| kept.message.clone())
        }

        /// The messages whose delivery has not ended.
        pub(in crate::runtime) fn pending(&self) -> Vec<KeptMessage> {
            let kept = self.0.store.kept.lock().unwrap();
            kept.values()
                .filter(|kept| kept.message.delivery.status == DeliveryStatus::Pending)
                .cloned()
                .collect()
        }

        /// Reads the inbox of `to`. A read takes the messages whose paste has not begun.
        pub(in crate::runtime) fn read(&self, to: &str) -> Vec<Message> {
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
        pub(in crate::runtime) async fn settle_by_deadline(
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
    pub(in crate::runtime) fn messages() -> (Arc<Messages>, Arc<Store>) {
        let store = Arc::<Store>::default();
        (Arc::new(Messages::new(store.clone())), store)
    }

    /// The number of `message`, which its ID carries.
    pub(in crate::runtime) fn number(message: &Message) -> u64 {
        message.message_id[1..].parse().expect("a message ID")
    }

    /// Keeps `message` under the next number and opens its delivery.
    pub(in crate::runtime) fn post_new(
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
    pub(in crate::runtime) fn message(number: u64, to: &str) -> Message {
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
