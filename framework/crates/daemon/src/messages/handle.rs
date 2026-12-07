//! The handle an agent's typist delivers messages through.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use facade_base::model::{agent::ManagedAgent, message::DeliveryFailure};
use tokio::time::Instant;

use super::{Deliveries, Outcome, PromptNotice, PromptWatch, warn};
use crate::store::{DraftDigest, DraftProof};
use crate::{blocking_in_place, pause_for_test};

/// What a typist may ask of the messages: whether a message is still to be typed, leave to paste
/// some, and how their delivery ended.
#[derive(Clone)]
pub(crate) struct DeliveryHandle(Arc<Deliveries>);

impl DeliveryHandle {
    pub(super) fn of(deliveries: Arc<Deliveries>) -> DeliveryHandle {
        DeliveryHandle(deliveries)
    }

    /// Whether message `number` is still to be typed: open, its paste not begun, and not read.
    pub(crate) fn still_to_type(&self, number: u64) -> bool {
        self.0
            .lock()
            .agents
            .get(&number)
            .is_some_and(|delivery| !delivery.pasted)
    }

    /// Whether the start prompt that `prompt` watches is still to be typed (START-43).
    pub(crate) fn prompt_still_to_type(&self, prompt: &PromptWatch) -> bool {
        self.still_to_type(prompt.number)
    }

    /// The sender of each delivery among `numbers` that is still open, with its number.
    pub(crate) fn open_senders(&self, numbers: &[u64]) -> Vec<(u64, String)> {
        let open = self.0.lock();
        numbers
            .iter()
            .filter_map(|number| {
                let delivery = open.agents.get(number)?;
                Some((*number, delivery.message.from.clone()))
            })
            .collect()
    }

    /// Writes that a paste of `numbers` begins, in that order and named by the first, and returns
    /// those it may type: the ones still to be typed. Returns None where the table could not write
    /// it: nothing may be typed then, or a restart could type it again.
    pub(crate) fn begin_paste(
        &self,
        numbers: &[u64],
        previous_draft: Option<u64>,
    ) -> Option<Vec<u64>> {
        let mut open = self.0.lock();
        let granted: Vec<u64> = numbers
            .iter()
            .copied()
            .filter(|number| {
                open.agents
                    .get(number)
                    .is_some_and(|delivery| !delivery.pasted)
            })
            .collect();
        if granted.is_empty() {
            return Some(granted);
        }
        facade_base::perf_mark!(
            "c1.commit.paste.start",
            facade_base::perf::MessageKey(granted[0])
        );
        if let Err(err) = blocking_in_place(|| self.0.table.begin_paste(&granted, previous_draft)) {
            warn(&format!("{err:#}; it is not typed now"));
            return None;
        }
        facade_base::perf_mark!(
            "c1.commit.paste.end",
            facade_base::perf::MessageKey(granted[0])
        );
        pause_for_test("after-paste-commit");
        for number in &granted {
            if let Some(delivery) = open.agents.get_mut(number) {
                delivery.pasted = true;
            }
        }
        Some(granted)
    }

    /// MSG-55: moves the deadline of the open deliveries among `numbers` on to `until`, for the
    /// settlement that waits for them.
    pub(crate) fn move_deadline(&self, numbers: &[u64], until: Instant) {
        let mut open = self.0.lock();
        for number in numbers {
            if let Some(delivery) = open.agents.get_mut(number) {
                delivery.moved_deadline = delivery.moved_deadline.max(Some(until));
            }
        }
    }

    pub(crate) fn observe_paste(&self, number: u64, draft: &DraftDigest) -> bool {
        blocking_in_place(|| self.0.table.observe_paste(number, draft)).unwrap_or_else(|err| {
            warn(&format!("{err:#}"));
            false
        })
    }

    pub(crate) fn forget_paste_draft(&self, number: u64) -> bool {
        blocking_in_place(|| self.0.table.forget_paste_draft(number))
            .inspect_err(|err| warn(&format!("{err:#}")))
            .is_ok()
    }

    pub(crate) fn record_cleanup(&self, number: u64, proof: DraftProof) -> bool {
        blocking_in_place(|| self.0.table.record_cleanup(number, proof)).unwrap_or_else(|err| {
            warn(&format!("{err:#}"));
            false
        })
    }

    /// Returns a durably reserved paste to the pending messages when no bytes were issued.
    pub(crate) fn release_unissued_paste(&self, numbers: &[u64]) -> bool {
        let mut open = self.0.lock();
        if let Err(err) = blocking_in_place(|| self.0.table.release_unissued_paste(numbers)) {
            warn(&format!("{err:#}; retaining the paste reservation"));
            return false;
        }
        for number in numbers {
            if let Some(delivery) = open.agents.get_mut(number) {
                delivery.pasted = false;
            }
        }
        true
    }

    /// Ends the deliveries among `numbers` still open, as `outcome` says.
    pub(crate) fn settle(&self, numbers: &[u64], outcome: Outcome) -> bool {
        self.0.settle(numbers, outcome, true)
    }

    /// Ends them as `settle` does, for a typist that notes each failure for its actor to log with
    /// what the input showed (MSG-54).
    pub(crate) fn settle_noted(&self, numbers: &[u64], outcome: Outcome) -> bool {
        self.0.settle(numbers, outcome, false)
    }

    /// Gives a due incident to the startup prompt under the paste fence. A paste already in
    /// flight keeps its real outcome and may leave the watchdog to report after success.
    pub(crate) fn prompt_notice(
        &self,
        prompt: &PromptWatch,
        agent: &ManagedAgent,
        incident: u64,
        reason: DeliveryFailure,
    ) -> PromptNotice {
        let mut open = self.0.lock();
        if let Some(delivery) = open.agents.get_mut(&prompt.number) {
            if let Some(owed) = &mut delivery.owes {
                owed.incident = Some((agent.clone(), incident));
            }
            if delivery.pasted {
                return PromptNotice::InFlight(delivery.settled.subscribe());
            }
            self.0.settle_open(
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
}
