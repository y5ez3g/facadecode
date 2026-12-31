//! Ending deliveries: by their typist or by their deadline.

use facade_base::model::message::{
    DeliveredVia, Delivery, DeliveryFailure, DeliveryStatus, FACADE, Message, TextWritten,
    failure_warning,
};
use facade_base::process::ProcessExit;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::bus::messages::{
    Deliveries, Due, Messages, OpenMap, PostedResult, RESPONSE_GRACE, Settled, warn,
};
use crate::records::{AgentTable, Settlement, Withdrawal};
use facade_kernel::runtime::ledger::{self, Outcome};

impl Messages {
    /// Saves an exit with its local notice.
    pub(in crate::bus) fn record_exit(
        &self,
        agents: &AgentTable,
        id: &str,
        exit: &ProcessExit,
        notice: Option<Message>,
        due: &Due,
    ) -> anyhow::Result<bool> {
        let mut open = self.deliveries.lock();
        let (saved, notice) = agents.record_exit(id, exit, notice.as_ref())?;
        if let Some(notice) = notice {
            self.deliveries.hand_local_result(&mut open, notice, due);
        }
        Ok(saved)
    }

    /// Ends the delivery of message `number` as `outcome` says, if it is still open.
    pub(in crate::bus) fn settle(&self, number: u64, outcome: Outcome) {
        self.deliveries.settle(&[number], outcome, true);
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
                let Some(delivery) = open.get(&number).filter(|delivery| delivery.pasted) else {
                    let timeout = Outcome::untyped(DeliveryFailure::Timeout);
                    self.deliveries
                        .settle_open(&mut open, &[number], timeout, true);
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
                    self.settle(number, Outcome::UNCONFIRMED);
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
            .get(&number)
            .is_some_and(|delivery| !delivery.pasted)
    }

    /// The deadline set at paste start, if later than `deadline` (MSG-55).
    fn moved_past(&self, number: u64, deadline: Instant) -> Option<Instant> {
        let open = self.lock();
        let later = open.get(&number)?.moved_deadline?;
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
        let still_open = numbers.iter().filter(|number| open.contains_key(number));
        ledger::Settlement {
            open_before: still_open.copied().collect(),
            retry: !self.settle_open(&mut open, numbers, outcome, warns),
        }
    }

    /// Ends the open deliveries among `numbers` as `outcome` says, `open` held: writes them in one
    /// transaction, tells their sends, and withdraws those the outcome takes back. Returns false if
    /// a required store commit failed.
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
        facade_base::perf_mark!(
            "c1.commit.result.start",
            facade_base::perf::MessageKey(numbers.first().copied().unwrap_or_default())
        );
        let withdrawal = if unissued {
            Withdrawal::UnissuedPaste(&withdrawals)
        } else {
            Withdrawal::Unstarted(&withdrawals)
        };
        let recorded = self.table.settle_messages(&writes, withdrawal);
        facade_base::perf_mark!(
            "c1.commit.result.end",
            facade_base::perf::MessageKey(numbers.first().copied().unwrap_or_default())
        );
        let written = match recorded {
            Ok(written) => written,
            Err(err) => {
                warn(&format!("{err:#}"));
                if unissued {
                    return false;
                }
                // The sends still learn what happened. After a restart the table shows what it
                // last wrote.
                withdrawals.clear();
                Settlement {
                    settled: ending.clone(),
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
            let to = message.to.clone();
            let settled = if withdrawals.contains(&number) {
                Settled::Withdrawn(Box::new(message))
            } else {
                Settled::Kept(Box::new(message))
            };
            ended.settled.send_replace(Some(settled));
            self.changed(&to);
        }
        true
    }

    fn hand_local_result(&self, open: &mut OpenMap, message: Message, due: &Due) {
        let settled = Deliveries::open(open, message.clone(), false);
        self.changed(&message.to);
        let _ = self.results.send(PostedResult {
            message,
            deadline: due.instant,
            settled,
        });
    }
}
