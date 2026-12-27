//! The handle an agent's typist delivers messages through.

use std::sync::Arc;

use tokio::time::Instant;

use super::{Deliveries, Outcome, warn};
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
        self.0.still_to_type(number)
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
    pub(crate) fn begin_paste(&self, numbers: &[u64]) -> Option<Vec<u64>> {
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
        if let Err(err) = blocking_in_place(|| self.0.table.begin_paste(&granted)) {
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
}
