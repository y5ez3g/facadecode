//! Ending deliveries: by their typist, by their deadline, and the results start prompts owe.

use std::sync::atomic::Ordering;

use facade_base::model::message::{
    DeliveredVia, Delivery, DeliveryFailure, DeliveryStatus, FACADE, Message, PromptOutcome,
    StartOutcome, TextWritten, failure_warning, start_result_text,
};
use facade_base::process::ProcessExit;
use facade_base::task::blocking_in_place;
use facade_base::{
    model::agent::{AgentRef, ManagedAgent},
    model::message::AgentDeliverStartResultArgs,
};
use tokio::sync::watch;
use tokio::time::Instant;

use crate::bus::messages::{
    Deliveries, Due, Messages, OpenMap, OwedResult, PostedResult, PromptNotice, PromptWatch,
    RESPONSE_GRACE, Settled, warn,
};
use crate::records::{Settlement, Store};
use facade_kernel::runtime::ledger::{self, Outcome};

impl Messages {
    /// Saves an exit with its local notice or the result owed by its failed first prompt.
    pub(in crate::bus) fn record_exit(
        &self,
        store: &Store,
        id: &str,
        exit: &ProcessExit,
        first_prompt: Option<u64>,
        notice: Option<Message>,
        due: &Due,
    ) -> anyhow::Result<bool> {
        let mut open = self.deliveries.lock();
        if let Some(number) = first_prompt
            && let Some(prompt) = open.agents.get(&number)
        {
            // The actor has settled any prompt it has typed. A recovered paste can still be
            // pending when its new daemon first learns the run ended.
            let outcome = if prompt.pasted {
                Outcome::Failed {
                    reason: DeliveryFailure::Ended,
                    text_written: TextWritten::Unknown,
                    enter_written: None,
                }
            } else {
                Outcome::untyped(DeliveryFailure::Ended)
            };
            self.deliveries
                .settle_open(&mut open.agents, &[number], outcome, true);
            anyhow::ensure!(
                !open.agents.contains_key(&number),
                "could not save the prompt result"
            );
        }
        let (saved, notice) = store.record_exit(id, exit, notice.as_ref())?;
        if let Some(notice) = notice {
            self.deliveries
                .hand_local_result(&mut open.agents, notice, due);
        }
        Ok(saved)
    }

    /// Ends the deliveries among `numbers` still open, as `outcome` says.
    pub(in crate::bus) fn settle(&self, numbers: &[u64], outcome: Outcome) {
        self.deliveries.settle(numbers, outcome, true);
    }

    /// Whether the start prompt that `prompt` watches is still to be typed (START-43).
    pub(in crate::bus) fn prompt_still_to_type(&self, prompt: &PromptWatch) -> bool {
        self.deliveries.still_to_type(prompt.number)
    }

    /// Gives a due incident to the startup prompt under the paste fence. A paste already in
    /// flight keeps its real outcome and may leave the watchdog to report after success.
    pub(in crate::bus) fn prompt_notice(
        &self,
        prompt: &PromptWatch,
        agent: &ManagedAgent,
        incident: u64,
        reason: DeliveryFailure,
    ) -> PromptNotice {
        let mut open = self.deliveries.lock();
        if let Some(delivery) = open.agents.get_mut(&prompt.number) {
            if let Some(owed) = &mut delivery.owes {
                owed.incident = Some((agent.clone(), incident));
            }
            if delivery.pasted {
                return PromptNotice::InFlight(delivery.settled.subscribe());
            }
            self.deliveries.settle_open(
                &mut open.agents,
                &[prompt.number],
                Outcome::untyped(reason),
                true,
            );
        }
        if prompt.failed_incident.load(Ordering::Relaxed) == incident {
            PromptNotice::Owned
        } else {
            PromptNotice::Report
        }
    }

    /// If delivery is still open one grace period after `deadline`, time out an unstarted
    /// paste. Give a started paste one more grace period before reporting it unconfirmed.
    /// Use the later deadline set at paste start when one exists (MSG-55).
    pub(in crate::bus) async fn settle_by_deadline(
        &self,
        number: u64,
        settled: &mut watch::Receiver<Option<Settled>>,
        mut deadline: Instant,
    ) {
        loop {
            if ended_by(settled, deadline + RESPONSE_GRACE).await {
                return;
            }
            {
                let mut open = self.deliveries.lock();
                let Some(delivery) = open.agents.get(&number).filter(|delivery| delivery.pasted)
                else {
                    let timeout = Outcome::untyped(DeliveryFailure::Timeout);
                    self.deliveries
                        .settle_open(&mut open.agents, &[number], timeout, true);
                    return;
                };
                if let Some(later) = delivery.moved_deadline.filter(|&later| later > deadline) {
                    deadline = later;
                    continue;
                }
            }
            if ended_by(settled, Instant::now() + RESPONSE_GRACE).await {
                return;
            }
            match self.deliveries.moved_past(number, deadline) {
                Some(later) => deadline = later,
                None => {
                    self.settle(&[number], Outcome::UNCONFIRMED);
                    return;
                }
            }
        }
    }
}

/// Waits until `settled` is told how its delivery ended, its inbox went, or `until`. Returns false
/// only where `until` came first.
async fn ended_by(settled: &mut watch::Receiver<Option<Settled>>, until: Instant) -> bool {
    tokio::select! {
        _ = settled.wait_for(Option::is_some) => true,
        () = tokio::time::sleep_until(until) => false,
    }
}

/// The delivery that `outcome` records, ending at `at`.
fn delivery_of(outcome: Outcome, at: &str) -> Delivery {
    let (reason, text_written, enter_written) = match outcome {
        Outcome::Typed => {
            return Delivery {
                status: DeliveryStatus::Success,
                reason: None,
                seen: None,
                text_written: TextWritten::Full,
                enter_written: Some(true),
                deadline: None,
                delivered_via: Some(DeliveredVia::TypedIntoInput),
                delivered_at: Some(at.to_string()),
            };
        }
        Outcome::Unissued { reason } => (reason, TextWritten::None, Some(false)),
        Outcome::Failed {
            reason,
            text_written,
            enter_written,
        } => (reason, text_written, enter_written),
    };
    Delivery {
        status: DeliveryStatus::Failure,
        reason: Some(reason),
        seen: None,
        text_written,
        enter_written,
        deadline: None,
        delivered_via: None,
        delivered_at: None,
    }
}

/// Whether `outcome` takes a message out of its inbox: it expired before any of it was written.
/// `pasted` says whether its paste is recorded as begun.
fn withdraws(outcome: Outcome, pasted: bool) -> bool {
    match outcome {
        Outcome::Unissued { .. } => pasted,
        Outcome::Failed {
            reason:
                DeliveryFailure::Timeout
                | DeliveryFailure::InputDraft
                | DeliveryFailure::InputInteraction
                | DeliveryFailure::InputUnknown,
            text_written: TextWritten::None,
            ..
        } => !pasted,
        _ => false,
    }
}

impl Deliveries {
    /// Whether message `number` is still to be typed: open, its paste not begun, and not read.
    pub(super) fn still_to_type(&self, number: u64) -> bool {
        self.lock()
            .agents
            .get(&number)
            .is_some_and(|delivery| !delivery.pasted)
    }

    /// The deadline set at paste start, if later than `deadline` (MSG-55).
    fn moved_past(&self, number: u64, deadline: Instant) -> Option<Instant> {
        let open = self.lock();
        let later = open.agents.get(&number)?.moved_deadline?;
        (later > deadline).then_some(later)
    }

    /// Ends the deliveries among `numbers` still open, as [`Deliveries::settle_open`] does.
    pub(super) fn settle(
        &self,
        numbers: &[u64],
        outcome: Outcome,
        warns: bool,
    ) -> ledger::Settlement {
        let mut open = self.lock();
        let still_open = numbers
            .iter()
            .filter(|number| open.agents.contains_key(number));
        ledger::Settlement {
            open_before: still_open.copied().collect(),
            retry: !self.settle_open(&mut open.agents, numbers, outcome, warns),
        }
    }

    /// Ends the open deliveries among `numbers` as `outcome` says, `open` held: writes them and the
    /// results they owe in one transaction, tells their sends, and withdraws those the outcome
    /// takes back. Returns false if a required store commit failed.
    /// With `warns`, logs a warning for each message it fails (MSG-54); a typist's actor logs its
    /// own, with what the input showed.
    fn settle_open(
        &self,
        open: &mut OpenMap,
        numbers: &[u64],
        outcome: Outcome,
        warns: bool,
    ) -> bool {
        let unissued = matches!(outcome, Outcome::Unissued { .. });
        let ending: Vec<u64> = numbers
            .iter()
            .copied()
            .filter(|number| {
                open.get(number)
                    .is_some_and(|delivery| !unissued || delivery.pasted)
            })
            .collect();
        if ending.is_empty() {
            return true;
        }
        let at = facade_base::time::iso_now();
        let delivery = delivery_of(outcome, &at);
        let writes: Vec<(u64, &Delivery)> =
            ending.iter().map(|number| (*number, &delivery)).collect();
        let mut withdrawals: Vec<u64> = ending
            .iter()
            .copied()
            .filter(|number| {
                let delivery = &open[number];
                delivery.message.from != FACADE && withdraws(outcome, delivery.pasted)
            })
            .collect();
        let due = Due::now();
        let mut failures = Vec::new();
        let mut results = Vec::new();
        if delivery.status == DeliveryStatus::Failure {
            for &number in &ending {
                let prompt = &open[&number];
                if let Some(owed) = &prompt.owes {
                    let (agent, incident) = match &owed.incident {
                        Some(facts) if delivery.reason != Some(DeliveryFailure::Ended) => {
                            facts.clone()
                        }
                        _ => (owed.agent)(),
                    };
                    results.push((
                        number,
                        result_message(&prompt.message, &delivery, owed, agent, &at, &due),
                    ));
                    failures.push((number, incident));
                }
            }
        }
        facade_base::perf_mark!(
            "c1.commit.result.start",
            facade_base::perf::MessageKey(numbers.first().copied().unwrap_or_default())
        );
        let recorded = blocking_in_place(|| {
            if unissued {
                self.table
                    .settle_unissued_paste(&writes, &results, &withdrawals)
            } else if withdrawals.is_empty() {
                self.table.settle_messages(&writes, &results)
            } else {
                self.table
                    .settle_with_withdrawals(&writes, &results, &withdrawals)
            }
        });
        facade_base::perf_mark!(
            "c1.commit.result.end",
            facade_base::perf::MessageKey(numbers.first().copied().unwrap_or_default())
        );
        if let Ok(written) = &recorded {
            for (number, incident) in failures {
                if written.settled.contains(&number) {
                    let owed = open[&number]
                        .owes
                        .as_ref()
                        .expect("a prompt that owes a result");
                    owed.prompt
                        .failed_incident
                        .store(incident, Ordering::Relaxed);
                }
            }
        }
        let written = match recorded {
            Ok(written) => written,
            Err(err) => {
                warn(&format!("{err:#}"));
                if unissued
                    || results.iter().any(|(_, result)| {
                        result
                            .result
                            .as_ref()
                            .is_some_and(|outcome| outcome.agent.exit.is_some())
                    })
                {
                    return false;
                }
                // The sends still learn what happened. After a restart the table shows what it
                // last wrote, and the prompts among them still owe their results.
                withdrawals.clear();
                Settlement {
                    settled: ending.clone(),
                    ..Settlement::default()
                }
            }
        };
        for number in ending {
            let Some(ended) = open.remove(&number) else {
                continue;
            };
            if !written.settled.contains(&number) {
                continue;
            }
            if warns
                && delivery.status == DeliveryStatus::Failure
                && let Some(reason) = delivery.reason
            {
                warn(&failure_warning(
                    &ended.message.from,
                    number,
                    &ended.message.to,
                    reason,
                ));
            }
            let message = Message {
                delivery: delivery.clone(),
                ..ended.message
            };
            if withdrawals.contains(&number) {
                let settled = match (delivery.reason, ended.expected_reply_to) {
                    (Some(DeliveryFailure::Timeout), Some(expected_reply_to)) => {
                        Settled::WithdrawnWhileWaiting {
                            message: Box::new(message.clone()),
                            expected_reply_to,
                        }
                    }
                    _ => Settled::Withdrawn(Box::new(message.clone())),
                };
                ended.settled.send_replace(Some(settled));
                self.removed(message.to);
            } else {
                ended
                    .settled
                    .send_replace(Some(Settled::Kept(Box::new(message.clone()))));
                self.updated(&message);
            }
        }
        self.hand_on(open, results, &written.results, &due);
        true
    }

    /// Hands results for the prompts the table settled to the daemon. Local results are already
    /// kept and open for delivery, and a remote result carries the creator's reserved number.
    fn hand_on(
        &self,
        open: &mut OpenMap,
        results: Vec<(u64, Message)>,
        written: &[u64],
        due: &Due,
    ) {
        for (prompt, mut result) in results {
            if !written.contains(&prompt) {
                continue;
            }
            let reference = result
                .message_ref
                .as_ref()
                .expect("a result's reserved reference");
            if reference.machine_id != self.machine_id {
                let recipient = AgentRef {
                    machine_id: reference.machine_id.clone(),
                    agent_id: result.to.clone(),
                };
                let _ = self.results.send(PostedResult::Remote {
                    args: AgentDeliverStartResultArgs {
                        recipient,
                        message: result,
                    },
                    deadline: due.instant,
                });
                continue;
            }
            result.message_ref = None;
            self.hand_local_result(open, result, due);
        }
    }

    fn hand_local_result(&self, open: &mut OpenMap, message: Message, due: &Due) {
        let settled = Deliveries::open(open, message.clone(), false, false, None);
        self.updated(&message);
        let _ = self.results.send(PostedResult::Local {
            message,
            deadline: due.instant,
            settled,
        });
    }
}

/// The result `prompt`, ending as `delivery` at `at`, owes its sender: from Facade Framework, under the
/// number the prompt keeps, on the sender's call, pending until `due`.
fn result_message(
    prompt: &Message,
    delivery: &Delivery,
    owed: &OwedResult,
    agent: ManagedAgent,
    at: &str,
    due: &Due,
) -> Message {
    let outcome = StartOutcome {
        agent,
        prompt: PromptOutcome {
            message_id: prompt.message_id.clone(),
            delivery: delivery.clone(),
        },
    };
    Message {
        message_ref: Some(owed.reference.clone()),
        from_machine_id: (outcome.agent.machine_id != owed.reference.machine_id)
            .then(|| outcome.agent.machine_id.clone()),
        reply_to_machine_id: None,
        message_id: owed.reference.message_id.clone(),
        from: FACADE.to_string(),
        from_name: None,
        to: prompt.from.clone(),
        text: start_result_text(&outcome),
        reply_to: None,
        command_line_reply: false,
        from_window: None,
        call_id: prompt.call_id.clone(),
        result: Some(outcome),
        at: at.to_string(),
        delivery: Delivery {
            status: DeliveryStatus::Pending,
            reason: None,
            seen: None,
            text_written: TextWritten::None,
            enter_written: Some(false),
            deadline: Some(due.at.clone()),
            delivered_via: None,
            delivered_at: None,
        },
    }
}
